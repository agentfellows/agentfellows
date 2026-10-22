# Waits and schedules

For a scenario-by-scenario guide (a daily report, "wake me in two hours", an approval with a deadline, an agent that schedules itself), read [scheduling scenarios](scheduling-scenarios.md) first; this page is how it works underneath.

How an agent comes back later: when a signal arrives, when a time comes, or on a schedule. Everything here is a row in Postgres, so it outlives restarts and deploys. Designed in [RFC 0002](rfcs/0002-rust-core.md) (transitions T2, T9, T10, T11), delivered in [M2](milestones/m2-waits-and-schedules.md).

## The picture

Every way back is a wake, merged and gated like any other. The clock's rows become wakes when they come due; a signal becomes a wake when it meets its wait.

```mermaid
flowchart LR
    subgraph shift["a shift ends"]
        ws["WaitForSignal<br/>key, timeout"]
        wu["WaitUntil<br/>time, reason"]
    end
    subgraph app["the application"]
        sig["signal(key, payload)"]
        st["set_timer, add_schedule"]
    end
    subgraph agent["the agent, through a tool"]
        self["wake_at, schedule_for<br/>(held to limits)"]
    end
    subgraph rows["rows in agent_shift"]
        waits[(waits)]
        signals[(signals)]
        timers[(timers)]
        schedules[(schedules)]
    end
    ws --> waits
    wu --> timers
    st --> timers
    st --> schedules
    self --> timers
    self --> schedules
    sig -- "a wait is open" --> waits
    sig -- "no wait yet: kept" --> signals
    signals -. "taken when the wait opens" .-> waits
    waits -- "signal, or timeout" --> wake["a wake"]
    timers -- "fire_at passed" --> wake
    schedules -- "a tick came due" --> wake
    wake --> merge["merged, gated,<br/>one shift per agent"]
```

Each worker's run loop first **promotes** what has come due (T2): in one transaction, under the same lock as claiming, it deletes due timers, moves schedules on, times out waits, and writes their wakes. A crash leaves all of that done or none of it. Each wake has a key naming what made it (`timer:follow-up@2026-10-09T10:00:00Z`, `schedule:digest@…`, `wait:17`), so even a second worker doing the same work could not wake the agent twice.

## What the shift sees

| Came from | `source` | `reason` |
|---|---|---|
| A signal for its wait | `signal` | `{"wait": "approval:x", "payload": <the signal's payload>}` |
| Its wait timing out | `timeout` | `{"wait": "approval:x"}` |
| `WaitUntil`, or a timer the application set | `timer` | the reason given |
| A schedule the application set | `schedule` | the schedule's reason |
| A timer or schedule the agent set itself | `self` | the agent's note to itself |

## Walkthroughs

### An approval across a restart

```mermaid
sequenceDiagram
    participant E as executor
    participant R as agent-shift
    participant DB as Postgres
    participant H as a human, through the application
    E->>R: shift ends: WaitForSignal("approval:x", timeout 2 days)
    R->>DB: shift waiting, wait open (one transaction)
    Note over R,DB: the process is killed and redeployed
    H->>R: signal("approval:x", {"approved_by": "editor"})
    R->>DB: wait signalled, wake (one transaction)
    R-->>H: Delivered { agent: "writer-1" }
    R->>E: a new shift, source signal, with the payload
```

The waiting shift has ended and holds no slot: other wakes still reach the agent meanwhile. The test `a_wait_outlives_its_process_and_a_signal_wakes_the_agent` kills the worker while the wait is open, starts another, signals, and sees the new shift receive `{"wait": "approval:x", "payload": {"approved_by": "editor"}}`.

**A signal that comes first** is kept in `signals`, and the wait takes it the moment it opens: `signal` returns `Stored`, and a second signal for the key returns `AlreadyStored` and is ignored. A signal and a wait for the same key take a lock on the key first, so neither can slip past the other.

**One wait per key.** A key names one wait (`approval:post-42`). An agent waiting again on its own key moves the wait to the new shift; a key another agent waits on fails the shift, with the reason on the record.

### "Wake me in two hours"

A shift ends with `WaitUntil { at, reason }`. That writes a timer for the agent, one per agent, so a later `WaitUntil` moves it. When the time passes, the agent is woken with source `timer`. The test `wait_until_wakes_the_agent_then_across_a_restart` kills the worker after the timer is set, and checks the wake came no earlier than the time asked for.

### A daily report, and a night with no worker

```text
 schedule every 300ms                                         worker killed           worker back
 ticks:     t0    t1    t2    t3    t4  │  t5    t6    t7    t8    t9  │  t10   t11   t12
 backfill all:  each wakes once ───────►│  all five wake the agent once each, late ──► on time
 backfill skip: each wakes once ───────►│  dropped (older than the grace)          ──► on time
```

A schedule is a five-field cron expression read in a time zone (`0 9 * * 1-5` in `Europe/London` is nine in the morning there all year), or a fixed interval. With `backfill: All`, every missed tick wakes the agent once; the wakes merge into its next shift. With `Skip`, a tick older than `schedule_grace` (default a minute) when a worker sees it is dropped. Observed in the tests: with `All`, every gap between ticks was exactly the interval, through a 1.5-second outage; with `Skip`, the outage shows as one gap of 1.2 seconds or more.

When the clocks change, a time that does not exist that day fires late by the jump (02:30 fires at 03:30), and a time that happens twice fires once.

### An agent that schedules itself

A support agent wants to check a pull request every hour until it merges. It cannot call agent-shift from its sandbox, so the application gives it a tool, checks its own rules, and calls:

```rust
runtime.schedule_for(
    &Schedule::every("reviewer-1", "check-pr-42", Duration::from_secs(3600))
        .count(24)
        .reason(json!("check PR 42; CI was red")),
).await?;
```

Each tick wakes the agent with source `self` and its note. When the pull request merges, it calls `cancel_self("reviewer-1", "check-pr-42")`. It can list what it has set with `self_schedules`, which shows only its own, never the application's.

Because such an agent causes shifts with no outside event, its own requests are held to limits, whatever the gate says:

| Limit | Default | Refused with |
|---|---|---|
| Timers and schedules set at once | 10 | `self_schedule_limit` |
| Shortest interval between ticks | 15 minutes | `interval_too_short` |
| A recurring schedule must have a count or an end | required | `no_end` |
| Latest end of a schedule | 30 days ahead (a schedule with only a count ends then) | `too_far_ahead` |
| Latest one-off timer | 90 days ahead | `too_far_ahead` |
| A key the application uses for its own | | `key_in_use` |

The refusal is `Error::Limit(limit)`, and `limit.code()` is the text above, for the application to pass back to the agent.

## What it does not do

- **It does not authenticate signals.** `signal` is a function call: whoever can make the application call it can answer the wait. The application checks who is asking.
- **It does not interpret reasons or payloads.** They are stored and passed on.
- **Limits are set per runtime,** not yet per agent.
- **Cron has five fields:** no seconds, no `@daily` names, no month or weekday names.
- **A wait's timeout and a timer fire when a worker sees them,** within the poll interval (default a second), and a wake still waits out the merge window.

## See it yourself

```sh
docker compose up -d --wait
cargo test -p system-tests --test waits --test schedules
cargo test -p agent-shift --lib    # cron and tick arithmetic, including the change of clocks
```

```sql
SELECT key, agent, status, timeout_at FROM agent_shift.waits ORDER BY id;
SELECT agent, key, owner, fire_at FROM agent_shift.timers;
SELECT agent, key, owner, coalesce(cron, interval_ms || 'ms'), next_at, remaining FROM agent_shift.schedules;
SELECT agent, source, reason, dedup_key FROM agent_shift.wakes WHERE source IN ('signal', 'timeout', 'timer', 'schedule', 'self');
```
