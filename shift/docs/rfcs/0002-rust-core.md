# RFC 0002: The Rust core: states, transitions and the API

- **Status:** Accepted (2026-10-09), and implemented for M1 to M3
- **Created:** 2026-10-08
- **Component:** the Rust crate `agent-shift`, at the repository root
- **Related:** [RFC 0001](0001-shift-model-and-guarantees.md) (the model, which stands), [ADR 0007](../decisions/0007-rust-as-implementation-language.md), [ADR 0008](../decisions/0008-a-scheduler-not-a-workflow-engine.md), [ADR 0009](../decisions/0009-a-state-machine-on-postgres.md), [the spike](../spikes/0001-rust-state-machine.md)

## Summary

How the model of RFC 0001 is built in Rust as a state machine on the application's Postgres: every table, every state, every transition with the one transaction that makes it, the leases, the Rust API, and the tests that must pass before the Rust version replaces the Go one. M1's scope (including the gate, deferral and outcomes) is built first, to parity with the Go version. The designs for M2 (waits, timers, schedules, self-scheduling) and M3 (pause, cancel) are set here too, so the schema grows without being reshaped, and are built in their milestones.

## Motivation

The spike showed the approach holds for wakes, merging, claims and recovery. Building it for real needs every state written down before it is coded, because the correctness of a state machine lives in its transitions: what each one reads, what it writes, what it requires to still be true, and what happens if the process dies on either side of it. This RFC is that list. Each row of the transitions table becomes code and a test.

## Design

### Principles

1. **One transition, one transaction.** A transition reads and writes only inside one database transaction. A crash leaves the state either before or after it, never between.
2. **The rows are the state.** Nothing that matters lives only in memory. A worker that dies loses nothing but its lease.
3. **Fencing.** Every write a worker makes about a shift it is running requires the shift to still be on that worker's attempt and in the state it expects. A worker that lost its shift can write nothing about it.
4. **Claims are serialised.** Claiming takes one transaction-scoped advisory lock, so the cap and the one-shift-per-agent rule are checked without races. A unique index makes the database refuse a second running shift for an agent even if the check were wrong.
5. **The executor runs at least once per shift that passes the gate.** Everything else happens exactly once.

### Tables

In one schema, `agent_shift`. Version 1 of the Rust schema starts fresh: nothing has been released, so the Go version's schema is not migrated.

| Table | Columns | Milestone |
|---|---|---|
| `agents` | `id`, `paused`, `paused_reason`, `pending_since` (oldest unanswered wake), `due_at` (when the next shift may start), `created_at` | M1 (`paused` used from M3) |
| `wakes` | `id`, `agent`, `source`, `reason` (JSON), `dedup_key`, `shift_id` (the shift answering it), `created_at` | M1 |
| `shifts` | `id` (the key), `agent`, `status`, `attempt`, `lease_until`, `gate_decision`, `gate_reason`, `outcome` (JSON), `wait_key`, `created_at`, `started_at`, `ended_at` | M1 |
| `timers` | `agent`, `key`, `fire_at`, `source` (`timer`, `self`), `reason`, `owner` (`app`, `agent`), `created_at`. Primary key `(agent, key)` | M2 |
| `schedules` | `agent`, `key`, `cron`, `time_zone`, `backfill` (`skip`, `all`), `next_at`, `ends_at`, `remaining`, `reason`, `owner`, `created_at`. Primary key `(agent, key)` | M2 |
| `waits` | `key` (primary key), `agent`, `shift_id`, `timeout_at`, `status` (`open`, `signalled`, `timed_out`), `created_at` | M2 |
| `signals` | `key` (primary key), `payload` (JSON), `created_at`, `taken_at` | M2 |
| `schema_version` | `version`, `applied_at` | M1 |

Indexes: wakes unique on `(agent, dedup_key)` where a key is set, and on unanswered wakes per agent; shifts unique on `agent` where `status = 'running'`, and on `lease_until` for running shifts; agents on `due_at`; timers on `fire_at`; schedules on `next_at`; waits on `timeout_at` for open waits.

### States of a shift

```mermaid
stateDiagram-v2
    [*] --> running: T3 claim
    running --> running: T4 renew, T5 take over
    running --> refused: T6 gate refuses
    running --> deferred: T7 gate says retry at
    running --> done: T8 executor done
    running --> failed: T8 executor failed or error, T6 gate error
    running --> waiting: T9 executor asks to wait
    running --> cancelled: T12 cancel
    refused --> [*]
    deferred --> [*]
    done --> [*]
    failed --> [*]
    waiting --> [*]
    cancelled --> [*]
```

A shift is `running` from its claim until it ends, through the gate and the executor. Every end state is final. Wakes that a `deferred` shift held are taken over by the agent's next shift; every other end state answers its wakes for good.

### Transitions

Each row is one transaction. "Requires" is checked inside it; if it no longer holds, the transaction writes nothing.

| # | Transition | Requires | Writes | Milestone |
|---|---|---|---|---|
| T1 | **Wake**, in the caller's transaction | | Agent row if new. Wake row, unless the key was used. If added: `pending_since` kept or set to now; `due_at` = earliest of (`pending_since` + merge limit, now + merge window). `NOTIFY` | M1 |
| T2 | **Promote** due timers, schedule ticks and timed-out waits into wakes, under the claim lock | Timer `fire_at`, schedule `next_at` or wait `timeout_at` has passed | A wake with a key naming the timer, tick or wait, so a repeat is ignored. The timer is deleted; the schedule's `next_at`, `remaining` and `ends_at` advance (or it is deleted at its end); the wait becomes `timed_out` | M2 |
| T3 | **Claim**, under the claim lock | Running shifts below the cap. The agent is due, not paused, with no running shift | Shift `running`, attempt 1, lease. The agent's unanswered wakes, and those held by its `deferred` shifts, point to it. The agent's `pending_since` and `due_at` cleared | M1 |
| T4 | **Renew** the lease | Shift `running`, same attempt | `lease_until` moved on | M1 |
| T5 | **Take over** a dead worker's shift, under the claim lock | Shift `running`, `lease_until` passed | Attempt + 1, new lease. The executor is called again with the same key | M1 |
| T6 | **Gate refuses**, or the gate returns an error | Shift `running`, same attempt | `refused` with the reason, or `failed` with the error. Ended | M1 |
| T7 | **Gate defers** to time t | Shift `running`, same attempt | `deferred` with the reason and t. Ended. The agent's `due_at` set to t if it has none sooner | M1 |
| T8 | **Executor ends** | Shift `running`, same attempt | `done` with the result, or `failed` with the reason or error. Ended | M1 |
| T9 | **Executor asks to wait**, for a signal (with an optional timeout) or until a time | Shift `running`, same attempt | `waiting`, ended. For a signal: a `waits` row, and if a signal with that key was already stored, it is taken at once and becomes a wake. For a time: a `timers` row | M2 |
| T10 | **Signal** a key | | If an open wait has the key: the wait becomes `signalled`, and a wake with the payload is written for its agent. If not: the signal is stored for a wait still to come | M2 |
| T11 | **Set or cancel** a timer or schedule, by the application or by the agent through it | Self-scheduling limits, for the agent's own | Insert, replace (same key) or delete the row | M2 |
| T12 | **Cancel** a shift | Shift `running` | `cancelled`, ended. The worker holding it sees this at its next renewal, drops the executor's run and calls `Executor::stop` | M3 |
| T13 | **Pause** or **resume** an agent | | `paused` set or cleared. Resuming sets `due_at` to now if the agent has unanswered wakes | M3 |

New wakes that arrive while an agent's shift is running, or while it is deferred, set its `due_at` as usual, so it gets a new shift once the running one ends, or asks the gate again before the deferral's time. A gate that means to keep the agent off until then says so again (as in the Go version).

### Leases

A running shift's lease lasts `lease` (default 30 seconds) and is renewed every third of that. If renewal fails, or finds the shift no longer `running` on its attempt, the worker drops the executor's future and calls `Executor::stop` with the key: in async Rust, dropping a future cancels it. Executors must therefore tolerate being stopped at any await point, which is the ordinary rule for async Rust code.

A worker that stalls (a long pause, or cut off from the database while its executor keeps going) can still be running when another worker takes the shift over. The guarantee is therefore that at most one shift per agent **holds its lease** at a time. Outcomes are still recorded once, by fencing, and the key makes the overlapping run harmless if the systems it calls remember keys. This replaces RFC 0001's "at most one shift per agent runs at any time", which only an engine that never recovers a live worker's shift could give.

### Finding work quickly

Workers `LISTEN` on a channel that T1 and T10 `NOTIFY`, so a wake is seen when its transaction commits. Polling (default every second) catches anything a notification missed, and the next due time: a worker sleeps until the soonest `due_at`, `fire_at`, `next_at`, `timeout_at` or `lease_until` that it knows of, or a notification, whichever comes first.

### The Rust API

```rust
use agent_shift::{Config, Runtime, Wake, Gate, Decision, Executor, Shift, Outcome};

// The application's executor: one method, plus `stop` for cancellation.
struct Support;

impl Executor for Support {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        // shift.key is stable across retries; use it as an idempotency key.
        Ok(Outcome::Done(serde_json::json!({ "replied": shift.wakes.len() })))
    }
}

struct Budget;

impl Gate for Budget {
    async fn decide(&self, shift: &Shift) -> Result<Decision, String> {
        Ok(Decision::Allow)
        // or Decision::Refuse { reason } or Decision::RetryAt { at, reason }
    }
}

let runtime = Runtime::new(Config::new(database_url, "2026-10"), Budget, Support).await?;
let worker = tokio::spawn({ let rt = runtime.clone(); async move { rt.run(shutdown).await } });

// In the application's own transaction:
let tx = client.transaction().await?;
agent_shift::wake(&tx, &runtime.merge(), &Wake::new("support-1", "ticket").key("ticket-812")).await?;
tx.commit().await?;
```

- `Gate` and `Executor` are traits because the application plugs them in. `AllowAll` is a gate that allows everything.
- `Decision` and `Outcome` are enums. M2 adds `Outcome::WaitForSignal { key, timeout }` and `Outcome::WaitUntil { at, reason }`.
- Times are `std::time::SystemTime`; durations are `std::time::Duration`.
- One error type, `agent_shift::Error`, an enum with a written-out `Display`: `Database`, `Schema` (missing, old, newer, not granted, each saying what to run), `Invalid` (a bad argument).
- The schema: `migrate(client)` applies what is missing and is safe to repeat; `MIGRATIONS` is the plain SQL for tools; `grant_sql(role)` gives the runtime role rows only. `Runtime::new` checks the schema version and refuses to start with an error that says what to run.
- Dependencies: `tokio`, `tokio-postgres`, `deadpool-postgres`, `serde_json`. M2 adds `jiff` for time zones; cron expressions are parsed by the crate's own small `cron` module.

### Tests that must pass before the Rust version replaces the Go one

1. **Every Go test, restated.** Each test in the Go version has a Rust test with the same scenario and the same assertions, except where this RFC changes a guarantee (the lease overlap), where the Rust test asserts the new guarantee instead.
2. **A kill point at every transition's boundary** (before and after each commit, T1 to T8 for M1, and the new ones as they are built), each followed by a second worker and a check of every guarantee.
3. **The stress test**, extended as states are added: workers killed at random, Postgres restarted once, gates that refuse and defer at random, executors that fail at random; then every invariant checked: every wake answered exactly once or held by a deferral still to come, no agent with two shifts holding leases at once, the cap never exceeded, every outcome recorded once.
4. **Mutation checks:** each safeguard (each "requires" in the transitions table, the unique index, the claim lock, fencing) removed in turn makes a test fail.
5. **Differential tests against the Go version.** A scenario (wakes with times, a gate's answers, an executor's results) is written once, as data, and run by a small harness in each language. The two must agree on everything that does not depend on timing: which agents ran, how many shifts ended in each state, which wakes each refusal, failure and success answered, and every recorded reason. Scenarios are chosen so that merging does not depend on the moment a worker polls.

### Layout and CI

The crate lives in `rust/` while the Go version is the reference, and moves to the repository root when it replaces it. CI gains a Rust job: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` against the Postgres service, the Postgres-restart test alone, and the differential tests.

## Alternatives considered

- **Keeping DBOS for the Rust version.** Its Rust SDK has no transactional steps, so record writes would be at-least-once. See [ADR 0009](../decisions/0009-a-state-machine-on-postgres.md).
- **A delayed shift for deferral**, as in the Go version. Setting the agent's `due_at` does the same with no extra row or workflow.
- **A queue table separate from `agents`.** The agent row already holds what a queue entry would: when it is due, and whether it is paused. A separate queue would be a second copy of that.
- **Claiming without a lock, relying on `SKIP LOCKED` and the unique index.** It works for one shift per agent, but the cap needs a count that two workers could both read as below the limit. The lock is held for a few milliseconds per claim.

## Security considerations

As in RFC 0001: reasons and payloads are stored and passed on, never interpreted; signals are an in-process call the application must authorise; the runtime role can read and write rows but cannot change the schema. Also: a `NOTIFY` payload carries only the agent's identifier, never a reason, since any role with access to the database can `LISTEN`.

## Open questions

- **TLS to Postgres.** Managed Postgres requires it. `tokio-postgres` needs a TLS crate for it (`rustls` or `native-tls`); which one, behind a feature or always on.
- ~~Configurable schema name.~~ Decided on 2026-10-09: the schema is always `agent_shift` for v0.1, which keeps the SQL plain. A configurable name can be added if someone needs two installations in one database.
- ~~The cron and time-zone crate for M2.~~ Decided on 2026-10-09: `jiff` for time zones and instants, and a five-field cron parser of our own (about a hundred lines, unit-tested across changes of clocks), rather than a cron crate: none was needed beyond that, and the parser is easy to read.
- **The claim lock's throughput** with many workers and very short shifts. Measured in the stress test; not expected to matter for agents.

## Implementation status

Built in `rust/` as of 2026-10-09: T1 (wake), T3 (claim), T4 (renew), T5 (take over; a worker never takes over a shift it is still running itself, and a shift the gate already allowed is not asked again), T6 and T7 (the gate's answer, recorded fenced; a deferral makes the agent due at its time in the same transaction), and T8 (the outcome). Tested by the system tests: merging, rollback, keys, the schema, the gate (key and wakes seen, refusal, deferral holding no slot, one shift per agent, the cap, errors and failures), kill points after the wake insert, claim, gate (allowing, refusing and deferring), run and finish, a lost lease, Postgres restarted, and a stress test with random kills, refusals and deferrals. Mutation-checked: deferral's due time, not asking the gate again, wakes carried over from a deferred shift, fencing, the cap, one shift per agent, take-over.

Also built: when a renewal finds the shift no longer this attempt's, or renewals have failed for a whole lease, the worker drops the executor's run and calls `Executor::stop` (the mechanism M3's cancel will use); and `LISTEN/NOTIFY`, with idle workers sleeping until the next agent is due, a notification, or the poll interval. Tested: a shift moved on while its executor runs is stopped and its result never recorded; a wake is picked up with a 30-second poll interval; the listener survives a Postgres restart. Mutation-checked: removing the notification and removing the stop each fail their test.

Differential tests built: five scenarios in `testdata/scenarios` (bursts, keys, the gate's refusals and errors with the executor's failures and errors, deferral, and a sequence of shifts), run by a Go harness that wrote the expected results and by a Rust harness that must match them. Both match. Every Go test now has a Rust counterpart, or does not apply to the Rust design: rebuilding with the same version (no code is replayed), the runtime leaving the application's pool open (the Rust runtime owns its pool), and custom schema names (see below).

**Parity with the Go version is reached for M1's scope.** Next: the Rust version replaces the Go one.

### M2: built on 2026-10-09

Schema version 2 adds `waits`, `signals`, `timers` and `schedules` as in the table above, with these differences: `waits` has its own `id` and keeps its history (only one wait per key is open at a time, by a partial unique index), and `signals` holds only signals not yet taken, without `taken_at`. `schedules` stores a cron expression and time zone, or an interval in milliseconds.

- **T2, promote.** At the top of each pass of the run loop, under the claim lock, in one transaction: due timers are deleted, open waits past their timeout become `timed_out`, due schedules move on (or are deleted at their count or end), and each writes its wake. Up to 100 of each per pass; a longer backlog continues in the next. Wake keys: `timer:<key>@<time>`, `schedule:<key>@<tick>`, `wait:<id>`. Kill point `after-promote`.
- **T9, wait.** The shift becomes `waiting` and, in the same transaction, a wait opens (or a timer is set, for `WaitUntil`, under the agent's key `agent-shift:wait-until`). A kept signal for the key is taken at once. A wait on a key another agent holds open fails the shift; on the agent's own, the wait moves to the new shift.
- **T10, signal.** `signal(tx, merge, key, payload)` in the caller's transaction, or `Runtime::signal`. Returns `Delivered { agent }`, `Stored`, or `AlreadyStored`. A signal and a wait for one key are serialised by a transaction-scoped advisory lock on the key, so neither can miss the other. Kill point `after-signal`.
- **T11, set and cancel.** `set_timer`, `cancel_timer`, `add_schedule`, `remove_schedule` for the application; `wake_at`, `schedule_for`, `self_schedules`, `cancel_self` for an agent, through the application. An agent's own are counted with its row locked, and may not take a key the application uses (`key_in_use`, a refusal added to RFC 0001's four). The agent sees and cancels only its own.
- **Backfill `skip`** drops ticks older than `Config::schedule_grace` (default a minute) when a worker sees them. `all` fires every missed tick.
- **The shift's view.** A signal's wake has the reason `{"wait": key, "payload": payload}`, a timeout's `{"wait": key}`, so the agent knows which wait ended.
- **The worker sleeps** until the soonest of `due_at`, `lease_until`, `fire_at`, `next_at` and `timeout_at`, or a notification. Setting a timer or schedule notifies.

Tested in `system-tests/tests/waits.rs` and `schedules.rs`, one test per exit criterion of M2, plus a signal before its wait, a key held by another agent, and a kill after promoting a timeout; cron and tick arithmetic are unit-tested in the crate. Not built: limits per agent (RFC 0001 allows them; the limits are per runtime).

### M3: built on 2026-10-09

- **T12, cancel.** `Runtime::cancel(key, reason)` sets a running shift `cancelled`, with `{"cancelled": reason}` as its outcome, and in the same transaction notifies `agent_shift_cancel` with the key and `agent_shift` with the agent. The worker running the shift keeps a nudge per shift; the cancel notification nudges its heartbeat, which renews at once, finds the shift no longer running, and takes the lease-lost path: the executor's future is dropped and `Executor::stop` is called. The notification is only a reason to check, so one sent by anyone else stops nothing. A missed notification is caught by the next routine renewal.
- **T13, pause and resume.** `pause(agent, reason)` creates the agent if needed and sets `paused`; claims and the worker's wait already skip paused agents. `resume(agent)` clears it and, if wakes are unanswered, makes the agent due at once, and notifies.
- **Records.** `shift(key)`, `shifts(agent, n)` and `agent(id)` return `ShiftRecord` (status, attempt, the gate's answer and reason, outcome, wait key, times, and the wakes answered), `WakeRecord` and `AgentRecord` (paused, due, unanswered wakes, the running shift). No schema change: version 2 serves.

Tested in `system-tests/tests/control.rs`, one test per exit criterion of M3, plus a forged cancel notification. This RFC is accepted with M3: every transition, T1 to T13, is built and tested.
