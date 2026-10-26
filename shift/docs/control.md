# Control and records

How the application stops an agent, or one of its shifts, and reads back what every shift did. Designed in [RFC 0002](rfcs/0002-rust-core.md) (transitions T12 and T13), delivered in [M3](milestones/m3-control.md).

## The picture

```mermaid
flowchart LR
    subgraph app["the application"]
        pause["pause(agent, reason)"]
        resume["resume(agent)"]
        cancel["cancel(shift, reason)"]
        read["shift(key), shifts(agent, n), agent(id)"]
    end
    subgraph rows["rows in agent_shift"]
        agents[(agents<br/>paused, due_at)]
        shifts[(shifts<br/>status, gate, outcome)]
        wakes[(wakes<br/>shift_id)]
    end
    worker["the worker running the shift"]
    pause --> agents
    resume -- "due now, if wakes waited" --> agents
    cancel -- "status cancelled" --> shifts
    cancel -. "NOTIFY agent_shift_cancel, key" .-> worker
    worker -- "renews at once: no longer running,<br/>so drops the run, calls Executor::stop" --> shifts
    read --> shifts
    read --> wakes
    read --> agents
```

## Pause and resume

A paused agent keeps everything that arrives for it: wakes, timer and schedule ticks, signals. No shift starts for it. `resume` makes it due at once if anything waited, and one shift answers all of it, merged as usual. Pausing does not stop a shift already running; cancel that.

The test `a_paused_agent_keeps_its_wakes_and_resuming_answers_them_in_one_shift` pauses an agent, sends three tickets, sees no shift for 800 milliseconds and three unanswered wakes on the agent's record, then resumes it and sees one shift answering tickets 1, 2 and 3.

## Recheck

A shift the gate put off waits for the time the gate gave. When what the gate would answer changes before then, such as the hours it allows work in, `recheck(agents)` makes each of those agents with wakes waiting due at once, so the gate is asked again now; a paused agent stays paused. It returns how many agents are due.

The test `a_recheck_asks_the_gate_again_before_the_retry_time` has a gate put a shift off for a minute, opens the gate, rechecks three agents (one waiting, one paused, one with nothing waiting) and sees only the waiting one run, within seconds.

## Cancel

```mermaid
sequenceDiagram
    participant A as application
    participant DB as Postgres
    participant W as worker (another process)
    participant E as executor
    A->>DB: cancel(key): status cancelled, ended, NOTIFY (one transaction)
    DB-->>W: notification: agent_shift_cancel, key
    W->>DB: renew the lease now
    DB-->>W: no longer running on this attempt
    W->>E: drop the run's future, then stop(key)
    Note over W,E: the run's result, if any, is never recorded
```

The record says `cancelled` the moment `cancel` returns, with `{"cancelled": reason}` as the outcome, and the shift's wakes count as answered. The worker holding the shift hears the notification and renews at once; the renewal finds the shift no longer running, which is the same path a lost lease takes, so the executor's future is dropped and `Executor::stop` is called with the key. Observed in `cancelling_a_running_shift_stops_it_within_a_second`: a worker in another process with a 30-second lease was stopped well inside a second.

**Why the renewal, not the notification itself, stops the run.** Any role that can connect to the database can send a notification. The worker treats one as a reason to check, not as an order: `a_forged_cancel_notification_stops_nothing` sends one for a running shift, and the shift finishes and is recorded `done`. If a notification is missed, the next routine renewal (every third of the lease) finds the cancel instead.

Only a running shift can be cancelled; `cancel` returns `false` for any other. A shift waiting for a signal has already ended; its wait is closed by a signal or its timeout.

## Records

| Question | Call | Answer |
|---|---|---|
| Which wakes did this shift answer? | `shift(key)` | `ShiftRecord.wakes`: source, reason, key and time of each, oldest first |
| What did the gate decide? | `shift(key)` | `gate` (`Allow`, `Refuse`, `Retry`, `Error`) and `gate_reason` |
| How did it end? | `shift(key)` | `status`, `outcome`, `wait_key`, `ended_at` |
| What has this agent done lately? | `shifts(agent, n)` | its latest n shifts, newest first, each with its wakes |
| Is it paused, waiting or running? | `agent(id)` | `paused` and the reason, wakes not yet answered, `due_at`, the running shift's key |

The records are for the application to show; agent-shift has no user interface. They are rows in the application's own database, so they are backed up and restored with it.

## What it does not do

- **Pausing is not cancelling.** A running shift carries on; cancel it if it must stop now.
- **Cancel stops the executor's run in this process,** by dropping its future, and asks `Executor::stop` to stop anything it started elsewhere: a sandbox, a remote job. agent-shift cannot reach those itself.
- **No cancel for an open wait.** Signal it, or let it time out.

## See it yourself

```sh
docker compose up -d --wait
cargo test -p system-tests --test control
```
