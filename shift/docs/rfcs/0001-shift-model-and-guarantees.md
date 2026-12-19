# RFC 0001: Shift model and guarantees

- **Status:** Accepted: for M1 on 2026-10-06, for M2 and M3 on 2026-10-09
- **Created:** 2026-10-06
- **Component:** the root package `shift`, `internal/engine`, `internal/store`
- **Related:** [ADR 0003](../decisions/0003-library-first.md), [ADR 0004](../decisions/0004-built-on-dbos.md), [ADR 0005](../decisions/0005-no-application-concepts.md)

## Summary

Defines wakes, shifts, the gate, the executor, waits and schedules; the records agent-shift keeps; the guarantees it makes; and a first sketch of the Go API. Everything later (control, SQLite, a server mode) builds on this model.

## Motivation

An application that runs agents on events meets the same five problems every time: bursts of events cause bursts of runs, one agent runs twice at once, work is lost on restart, long waits break across deploys, and there is no single place to refuse a run. Without a defined model, each application solves them partly and differently. This RFC solves them once.

## Design

### Records

agent-shift keeps three tables of its own, in its schema (default `agent_shift`), beside the engine's tables (default schema `agent_shift_engine`).

| Record | Fields |
|---|---|
| **Agent** | identifier, paused, paused reason, created time |
| **Wake** | identifier, agent, source, reason (JSON), deduplication key, created time, the shift that answered it |
| **Shift** | identifier, agent, status, the gate's decision and reason, attempt, started and ended times, outcome (JSON), the wait it ended in |

An agent is created on its first wake. Wakes are rows, not only workflow inputs, so that a shift can answer every wake that arrived, with every reason, and so that the record shows which wakes each shift answered.

### Life of a wake

```mermaid
sequenceDiagram
    participant App as Application
    participant AS as agent-shift
    participant Gate as Gate
    participant Ex as Executor
    App->>AS: Wake(agent, source, reason), in the app's transaction
    Note over AS: wake row written,<br/>a nudge enqueued, same transaction
    AS->>AS: nudge debounces per agent<br/>(window, with a limit from the first wake)
    AS->>AS: shift enqueued on the queue<br/>partitioned by agent, limit one
    AS->>AS: shift claims every unanswered wake for the agent
    AS->>Gate: may this shift run?
    alt refuse
        Gate-->>AS: refuse, reason
        Note over AS: shift recorded as refused,<br/>its wakes answered
    else later
        Gate-->>AS: try again at T
        Note over AS: shift recorded as deferred and ended;<br/>a new shift for the agent waits until T,<br/>holding no slot, and claims its wakes
    else run
        Gate-->>AS: run
        AS->>Ex: Run(shift), with the shift's key
        Ex-->>AS: outcome
        Note over AS: outcome recorded once
    end
```

1. **Wake.** The application calls `Wake`. If it passes its transaction, the wake row and a small "nudge" workflow are written in it, so both exist if and only if it commits. A wake with a deduplication key that was already seen is ignored.
2. **Merge.** The nudge debounces per agent: further nudges within the window push the start back, but never past a limit measured from the first. Two stages are needed because the engine cannot deduplicate and partition on one queue ([ADR 0004](../decisions/0004-built-on-dbos.md)).
3. **Queue.** The merged nudge enqueues a shift on a queue partitioned by agent with a limit of one, under a cap on all shifts.
4. **Claim.** When the shift starts, it claims every unanswered wake for its agent in one transaction. Wakes that arrive after the claim start a new round, which waits for this shift to end.
5. **Pause check.** If the agent is paused, the shift ends at once and its wakes are returned unanswered. Resuming nudges the agent.
6. **Gate.** The gate decides. Its answer is recorded with the shift. A deferred shift ends at once rather than sleeping, so that agents put off (a spent budget, a rate limit) never fill the cap and block the others: a new shift for the agent waits, holding no slot, until the time given, and claims the deferred shift's wakes with any that arrived meanwhile. A wake that arrives meanwhile starts a shift of its own, which asks the gate again. An error from the gate fails the shift, with the error recorded.
7. **Run.** The executor runs the agent and returns an outcome. The call is a step: after a crash it runs again with the same shift key. An error from the executor fails the shift, with the error recorded.
8. **Record.** The outcome is written exactly once, in the same transaction as the engine's checkpoint.

### Outcomes and waits

| Outcome | Meaning | What happens next |
|---|---|---|
| `done` | The shift finished its work | Nothing, until the next wake |
| `failed` | The shift could not finish, or the gate or the executor returned an error | Recorded. Retrying is the application's choice: it wakes the agent again |
| `refused` | The gate refused it | Recorded with the gate's reason. Its wakes count as answered |
| `deferred` | The gate said to try again at a time | A new shift for the agent waits until then and takes over the wakes |
| `waiting` with a signal | The agent asked for something, such as an approval | A wait starts, named by a key the executor chooses (`approval:post-42`). `Signal(key, payload)` ends it and wakes the agent with source `signal` and the reason `{"wait": key, "payload": payload}`. An optional timeout wakes the agent with source `timeout` |
| `waiting` until a time | "Wake me in two hours" | A durable sleep, then a wake with source `timer` |
| `cancelled` | Cancelled by the application | See control, below |

A wait is a separate workflow from the shift, so a waiting agent holds no shift and other wakes still reach it.

### Schedules

A schedule is a cron expression with an agent, a reason, a time zone and a backfill choice: `skip` (missed ticks are dropped) or `all` (each missed tick wakes the agent). Each tick is a wake with source `schedule`, merged like any other. Schedules are stored in the database and may be added and removed while running.

### Self-scheduling

An agent may decide when it should next run: "remind me at 9 tomorrow", "check this pull request every hour until it merges", "follow up with the customer in three days". The agent becomes one of its own event sources. Its timers and schedules produce wakes with source `self`, merged and gated like any other.

An agent in a sandbox cannot call agent-shift. The application gives it a tool (for example an MCP tool, `schedule_wake`) and calls agent-shift on its behalf, so the application's own rules apply first.

| Operation | Meaning |
|---|---|
| `WakeAt(agent, time, reason, key)` | A one-off timer, set at any moment, not only at the end of a shift. Setting the same key again replaces the timer |
| `ScheduleFor(agent, spec)` | A recurring schedule owned by the agent: a cron expression or an interval, a reason, a key, and an end |
| `SelfSchedules(agent)` | The agent's own timers and schedules, so it can see what it has set |
| `CancelSelf(agent, key)` | The agent cancels one of its own, for example when the pull request has merged |

The reason is the agent's note to its future self ("check PR 42; last time CI was red"). It arrives with the wake. Restoring fuller context, such as earlier conversation or files, is the executor's job.

Because a self-scheduling agent can cause shifts with no outside event at all, agent-shift enforces limits of its own, whatever the gate decides:

| Limit | Default |
|---|---|
| Active self-set timers and schedules per agent | 10 |
| Shortest interval for a self-set schedule | 15 minutes |
| Every recurring self-set schedule has an end: a count, an end time, or both | Required. The longest allowed end is 30 days ahead |
| How far ahead a one-off timer may be set | 90 days |

A request over a limit is refused with a reason the application can pass back to the agent (`self_schedule_limit`, `interval_too_short`, `no_end`, `too_far_ahead`, and `key_in_use` for a key the application already uses). The limits are set per runtime; limits per agent are not built yet. Schedules set by the application are not subject to them.

### Control

- **Pause and resume** an agent. Paused agents keep their wakes. Resuming nudges them.
- **Cancel** a shift. agent-shift records `cancelled`, drops the executor's run and calls `Executor.Stop` with the shift's key, so anything the executor started elsewhere can be stopped too. (The first design cancelled a workflow; the Rust core has none, see [RFC 0002](0002-rust-core.md).)

### Guarantees

| Guarantee | Holds when |
|---|---|
| A wake exists if and only if the application's transaction commits | The wake was given the transaction |
| Every accepted wake is answered by exactly one shift, or by a recorded refusal | Always, after any number of crashes |
| At most one shift per agent runs at any time | Across all processes sharing the database |
| Records are written once | Always |
| The executor is called at least once per shift that passes the gate | It may be called again after a crash, with the same key |
| An agent's self-set schedule with a count of N wakes it exactly N times, and never after its end | Always |
| A database restart loses nothing that committed | Always. Work cut off by the restart resumes when the database is back, and the executor is called again with the same key |
| After the database is restored from a backup, a shift replayed from the restored records reaches the executor with its original key | Always: keys are stored with the shift when it is created, never made up when the executor is called |
| Waits and schedules survive restarts and deploys | The configured version is unchanged, or the old version's work has drained ([ADR 0004](../decisions/0004-built-on-dbos.md)) |

A restore from a backup is the application's operation, not agent-shift's: its records are in the application's database, so they are backed up and restored with it, to the same moment. Whatever agents did between that moment and the loss still happened in the world, but the restored records show it as not done, so those shifts run again. The executor's key is what makes that harmless, if the systems it calls remember keys. Losing less needs point-in-time recovery or a synchronous replica, which are Postgres features, not agent-shift's.

agent-shift does not guarantee the order of shifts between different agents, or that shifts between agents are fair (see open questions).

### The Go API, first sketch

```go
import shift "github.com/agentfellows/agent-shift"

rt, err := shift.New(ctx, shift.Config{
    Pool:        pool,          // the application's *pgxpool.Pool; its settings are copied
    Version:     "2026-10-06",  // required; change it only on purpose
    Gate:        gate,
    Executor:    executor,
    MergeWindow: 5 * time.Second,
    MergeLimit:  time.Minute,
    MaxShifts:   8,             // across all agents
})
rt.Start(ctx)
defer rt.Stop(ctx)

// In the application's own transaction.
err = rt.Wake(ctx, shift.Wake{
    Agent:  "support-1",
    Source: "ticket",
    Reason: json.RawMessage(`{"ticket": 812}`),
    Key:    "ticket-812",
}, shift.InTx(tx))

err = rt.Signal(ctx, "approval:post-42", json.RawMessage(`{"approved": true}`))
err = rt.Pause(ctx, "support-1", "budget spent")
err = rt.Cancel(ctx, shiftID)
shifts, err := rt.Shifts(ctx, shift.ForAgent("support-1"))
```

```go
type Gate func(ctx context.Context, s shift.Pending) (shift.Decision, error)
// shift.Allow(), shift.Refuse(reason), shift.RetryAt(t, reason)

type Executor interface {
    Run(ctx context.Context, s shift.Shift) (shift.Outcome, error) // s.Key is stable across retries
    Stop(ctx context.Context, key string) error
}
```

The runtime never changes the schema. The application installs it in its own migration step, as the role that owns the schema, in one of two ways:

- `shift.Migrate(ctx, conn, schema)` applies whatever is missing, for both agent-shift's tables and the engine's, and is safe to run again. agent-shift's tables carry their own version in `schema_version`.
- `shift.MigrationSQL(schema)` returns the SQL for an empty database, for migration tools that apply plain SQL. The statements run one at a time, outside a transaction, because some engine statements create indexes concurrently.

`shift.GrantSQL(schema, role)` then gives the application's runtime role select, insert, update and delete on both schemas, including tables a later migration adds, and nothing more. On start, the runtime checks that the schema is at the version it expects, and refuses to start with an error that says what to run if not.

## Alternatives considered

- **A separate server** ([ADR 0003](../decisions/0003-library-first.md)): every application would need an outbox to wake an agent atomically.
- **The engine's debouncer alone, carrying the latest wake as input:** loses every reason but the last. Fine for a mailbox, where the inbox is the truth; not in general.
- **A queue of our own on `SELECT ... FOR UPDATE SKIP LOCKED`:** simple for the queue, but durable sleeps, signals, schedules and recovery would all be rebuilt.
- **Temporal:** a separate service to run, and workflow state apart from the application's data.

## Security considerations

- **Wake reasons are untrusted.** They may contain text written by agents or outsiders. agent-shift stores and passes them on, never interprets them.
- **A flood of wakes** costs one shift per merge window per agent at most, and every shift passes the gate. A gate that always allows offers no protection against cost.
- **A self-scheduling agent can cause cost with no outside event,** and an injected instruction could ask it to schedule itself often. The limits above bound that, the source `self` lets the gate treat such wakes more strictly, and every self-set schedule ends.
- **Signals are an in-process API.** Whoever can make the application call `Signal` can approve. The application must authenticate the human or system behind it.
- **The executor runs with whatever rights the application gives it.** agent-shift gives it a key and nothing else.
- **The runtime role** cannot change the schema. A compromised application process can still write any shift record; the record is the application's, not an audit log.

## Decisions for M1

Settled on 2026-10-06, each checked against DBOS v1.5.0 on Postgres 18 with an owner role and a runtime role that cannot create anything.

| Question | Decision | Evidence |
|---|---|---|
| How does a wake in the caller's transaction reach the debouncer? | The transaction writes the wake row and enqueues one plain nudge workflow per wake, with no deduplication. The nudge calls the debouncer from inside its workflow. Deduplicating inside the caller's transaction is not used: a refused enqueue would abort the caller's transaction | Five wakes, one rolled back: the rolled-back wake left nothing, and one merged run saw the other four reasons |
| Which pool does the engine use? | Its own, opened from a copy of the application pool's settings: the same database and role. See [ADR 0006](../decisions/0006-the-engine-owns-its-pool.md) | Shutting the engine down closed the pool it was given. With its own pool, the application's pool stayed open, and wakes in the application's transactions still merged |
| Schema names | `agent_shift` for agent-shift's records, `agent_shift_engine` for the engine's tables. Both configurable. Kept apart so that an engine upgrade touches only its own schema | DBOS ran with its tables in a schema of our choosing |
| Can an application that uses DBOS itself embed agent-shift? | Yes. Two engines in one process, in separate schemas, both launched and ran workflows | Tested |
| Where does the executor run? | In the application's process only, for v0.1. Handing shifts to remote workers is for later | A decision of scope |

## Open questions

- ~~For M2: a signal sent before its wait exists.~~ Decided on 2026-10-09: signals are kept in their own table, and a wait takes any kept signal for its key as it opens ([RFC 0002](0002-rust-core.md)).
- ~~For M2: should an agent see and cancel schedules the application set for it?~~ Decided on 2026-10-09: only its own. The application's schedules are the application's to show or change.
- **For v0.2:** fairness between agents. The engine's partitioned queue is not fair. Priority by waiting time, or round robin by agent?
- **For v0.2:** SQLite, and which guarantees hold with one process.

## Implementation status

M1 to M3 are built, in Rust ([RFC 0002](0002-rust-core.md) records how). M1 implemented wakes, merging, the queue, the gate, the executor and the records on Postgres. M2 implemented waits, schedules and self-scheduling. M3 implemented pause, resume, cancel and queries. Fairness, caps per group and SQLite follow in v0.2.
