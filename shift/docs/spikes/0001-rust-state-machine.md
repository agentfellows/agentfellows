# Spike: agent-shift in Rust, as a state machine on Postgres

- **Status:** Record of a spike · **Date:** 2026-10-08 · **Code:** branch `spike/rust`, folder `rust/` · **Led to:** [ADR 0009](../decisions/0009-a-state-machine-on-postgres.md)

The question: can agent-shift's core be built in Rust directly on Postgres, with no workflow engine, and keep the guarantees the Go version (on DBOS) has? This spike covers M1's scope: wakes, merging, one shift per agent, a cap on all shifts, crash recovery. It leaves out the gate, deferral, waits, schedules and control.

## The design

Everything durable is a row in agent-shift's own three tables. There is no engine and no second copy of the state.

```mermaid
stateDiagram-v2
    [*] --> due: wake (in the caller's transaction)<br/>sets the agent's due_at
    due --> running: claim, one transaction<br/>shift row + its wakes + a lease
    running --> running: lease renewed while the executor works
    running --> running: lease expired, worker gone:<br/>another worker takes over, attempt + 1
    running --> done: outcome recorded,<br/>only by the attempt that holds it
    done --> [*]
```

| Rule | How |
|---|---|
| A wake exists if and only if the caller's transaction commits | It is two rows written through that transaction. No nudge, no queue |
| A burst merges | The wake sets the agent's `due_at`: the merge window after the latest wake, capped at the merge limit after the first |
| One shift per agent | The claim checks it, and a unique index on running shifts makes the database refuse a second |
| The cap | Claims take one transaction-scoped advisory lock, so the count they check cannot race |
| A dead worker's shift is finished | A running shift holds a lease. Past the lease, another worker takes it over on the next attempt |
| A result is recorded once | Finishing requires the shift still be on the finisher's attempt |

## What the tests found

| Test | Result |
|---|---|
| Ten wakes become one shift that sees all ten, in order | Pass |
| A wake in a rolled-back transaction leaves nothing | Pass |
| A used key is ignored, before and after its shift | Pass |
| A wake during a shift starts another after it | Pass |
| Killed mid-run: the next worker reruns the executor with the same key and records the shift once | Pass |
| Killed at each step boundary (inside the waking transaction, after the claim, after the run, after recording) | Pass at every point. The executor ran 0, 1, 2 and 1 times respectively, as it should |
| A worker alive but no longer renewing its lease loses the shift, and its late result is not recorded | Pass |
| Postgres restarted mid-shift: the shift finishes once; wakes made during the outage either fail and leave nothing or succeed and are recorded | Pass, four runs out of four (77 or 78 of 80 wakes succeeded each time) |
| Stress: 3 worker processes, 20 agents, about 520 wakes, 24 workers killed at random over 12 seconds | Pass, three runs out of three. No overlap for an agent, the cap never exceeded, every wake answered, every shift run |

Each safeguard was removed in turn to check that a test notices:

| Safeguard removed | Caught by |
|---|---|
| The attempt check when recording | The lost-lease test |
| The cap | The stress test, with dozens of violations |
| One shift per agent (the check and the unique index) | The stress test |
| Taking over expired leases | Three crash tests: killed shifts never finished |

## What it shows that the Go version does not

- **A dead worker's work is recovered by any other worker,** after its lease. DBOS recovers a process's unfinished work when a process with the same executor ID starts again. With several processes, each needs its own ID, and something must recover a dead one's work. The Go version was only ever tested with one process at a time.
- **No workarounds.** None of the Go version's DBOS workarounds exist here: no two-stage merge, no separate pool, no pinned version, no delayed child workflow, no duplicate state. Upgrading the application changes nothing about recovery, because no code is replayed.

## The price, stated plainly

- **Leases can overlap.** A worker that stalls past its lease (a long pause, or cut off from the database while its executor keeps going) can still be running when another worker takes the shift over. Recording stays exactly once, but the executor can run twice at the same time. The executor's key is what makes that harmless. A real version should also stop the executor when a renewal fails, which narrows the window without closing it. DBOS avoids the overlap by not recovering live work at all.
- **We own the correctness.** These tests are evidence, not proof. The real version needs the same tests extended to every new state (deferral, waits, schedules, pause, cancel), and differential tests against the Go version.
- **Claims run one at a time** across all workers. Each takes a few milliseconds, which is ample for agents, whose shifts last seconds to minutes. It would limit a general job queue.
- **Latency.** Workers poll every 50ms. A real version would use `LISTEN/NOTIFY`, which Postgres delivers on commit.

## Sizes

- The Rust library is 450 lines, and the test worker and tests 816 more. The Go version's non-test code is 1,145 lines, but it also covers the gate, the executor's outcomes and deferral, so the two are not directly comparable.
- `cargo check` takes 14 seconds from scratch with 4 build jobs. The dependencies are `tokio`, `tokio-postgres`, `deadpool-postgres` and `serde_json`, with no compile-time macros.

## Not covered

The gate and deferral, waits for signals, cron schedules, self-scheduling, pause, resume and cancel. Each is a row with a time or a state, claimed under the same lock, but none is built or tested here.
