# Scheduling scenarios

How an agent runs on time: every way agent-shift can bring an agent back later, one real scenario at a time, with the code, a timeline, and exactly what the agent sees when it runs. For how it is built underneath, see [waits and schedules](waits-and-schedules.md).

## The one idea to hold

Everything that comes from the clock becomes a **wake**, the same as a ticket or a message. A wake does not run the agent directly. It goes into the agent's queue, is merged with any other wakes that arrive close together, is put to your **gate**, and then your **executor** runs one **shift** that receives all of them.

```mermaid
flowchart LR
    subgraph sources["where wakes come from"]
        ev["your events<br/>tickets, messages"]
        sch["schedules<br/>cron or interval"]
        tim["timers<br/>one-off"]
        wait["waits<br/>a signal or a timeout"]
    end
    ev --> q
    sch --> q
    tim --> q
    wait --> q
    q["the agent's wakes<br/>merged for a few seconds"] --> gate{"your gate:<br/>run now, refuse,<br/>or later?"}
    gate -- run --> shift["one shift<br/>your executor runs the agent<br/>with every wake"]
    gate -- refuse --> rec["recorded, with the reason"]
```

So the questions "why is my agent running?" and "what should it do?" always have the same answer: look at `shift.wakes`. Each wake says where it came from (`source`), why (`reason`, the JSON you or the agent attached), and which tick, timer or wait it was (`key`).

## Which tool for which job

| You want | Use | Set by | The agent sees `source` |
|---|---|---|---|
| A report every weekday at nine | A cron schedule, `add_schedule` | your application | `schedule` |
| A sweep every fifteen minutes | An interval schedule, `add_schedule` | your application | `schedule` |
| A reminder at one moment | A timer, `set_timer` | your application | `timer` |
| "Wake me in two hours" at the end of a shift | `Outcome::WaitUntil` | the agent's shift | `timer` |
| A human's approval, with a deadline | `Outcome::WaitForSignal`, then `signal` | the agent's shift, then your application | `signal`, or `timeout` |
| The agent reminds itself on its own initiative | `wake_at`, through a tool you give it | the agent | `self` |
| The agent checks something hourly until it is done | `schedule_for`, through a tool, then `cancel_self` | the agent | `self` |

The rest of this page goes through each, then what happens when ticks collide with other work, with downtime, with a paused agent, and with your gate.

---

## 1. A daily report at nine, in the reader's time zone

**You want:** the report writer to run at 09:00 London time on weekdays, all year, through the clock changes.

```rust
runtime.add_schedule(
    &Schedule::cron("reporter-1", "daily-digest", "0 9 * * 1-5", "Europe/London")
        .reason(json!({ "report": "daily digest" })),
).await?;
```

```mermaid
sequenceDiagram
    participant S as the schedule (a row)
    participant R as agent-shift
    participant E as your executor
    Note over S: Monday 09:00 London
    S->>R: tick: a wake for reporter-1
    R->>E: shift with 1 wake
    Note over E: source "schedule"<br/>reason {"report": "daily digest"}
    Note over S: Tuesday 09:00 London ... and so on
```

**What the agent sees:** one wake with `source: "schedule"`, `reason: {"report": "daily digest"}`, `key: "schedule:daily-digest@2026-10-12T08:00:00Z"`. The key names the exact tick, so a tick can never wake the agent twice, even with several processes running.

**Good to know:**
- The cron expression has five fields (minute, hour, day of month, month, day of week) and is read in the time zone you give. Nine in London is 08:00 UTC in summer and 09:00 UTC in winter; you do not adjust anything.
- When the clocks go forward and a time does not exist that day, the tick fires late by the length of the jump (02:30 fires at 03:30). When they go back and a time happens twice, it fires once.
- `add_schedule` with the same agent and key again replaces the schedule. `remove_schedule(agent, key)` stops it.
- A schedule you set runs until you remove it; give it `.count(n)` or `.until(time)` to end it.

## 2. A sweep every fifteen minutes

**You want:** a watcher agent to look at a queue every fifteen minutes.

```rust
runtime.add_schedule(
    &Schedule::every("watcher-1", "inbox-sweep", Duration::from_secs(15 * 60))
        .backfill(Backfill::All),
).await?;
```

The first tick is fifteen minutes after you add the schedule, then every fifteen minutes on that rhythm. An interval does not drift: if one shift takes four minutes, the next tick is still on the quarter hour, not four minutes late.

**What the agent sees:** `source: "schedule"`, your reason (here `null`), and the tick's key.

## 3. What happens to ticks missed while nothing was running

Your service is down from 10:05 to 10:50. A fifteen-minute schedule had ticks at 10:15, 10:30 and 10:45. What happens when a process starts again depends on the schedule's **backfill**:

```mermaid
gantt
    dateFormat HH:mm
    axisFormat %H:%M
    section the service
    running            :done, 10:00, 5m
    down               :crit, 10:05, 45m
    running again      :done, 10:50, 20m
    section ticks
    10:15 missed       :milestone, 10:15, 0m
    10:30 missed       :milestone, 10:30, 0m
    10:45 missed       :milestone, 10:45, 0m
    11:00 on time      :milestone, 11:00, 0m
```

| Backfill | At 10:50 | Then |
|---|---|---|
| `Backfill::Skip` (the default) | the missed ticks are dropped: they are older than a minute (`Config::schedule_grace`) | 11:00 runs on time |
| `Backfill::All` | three wakes, one per missed tick; they **merge into one shift**, so the agent runs once and sees all three | 11:00 runs on time |

**Choose `Skip`** when only the latest state matters: "check the queue now" is as good as three checks. **Choose `All`** when every tick stands for something that must be accounted for, such as one hourly summary per hour.

A short hiccup is not "missed": a tick less than a minute old when a process sees it still fires, under either choice.

## 4. A reminder at one moment

**You want:** to remind the account manager agent about a renewal at a fixed time.

```rust
runtime.set_timer(
    &Timer::new("support-1", "renewal-reminder", renewal_time)
        .reason(json!({ "customer": 42 })),
).await?;
```

**What the agent sees:** one wake with `source: "timer"` and your reason. Setting a timer with the same agent and key again moves it; `cancel_timer(agent, key)` removes it. The timer is a row, so a restart in between changes nothing.

## 5. "Wake me in two hours"

**You want:** the agent started a deploy and wants to come back and check it, without holding anything open meanwhile.

The agent's shift **ends** with this outcome:

```rust
Ok(Outcome::WaitUntil {
    at: SystemTime::now() + Duration::from_secs(2 * 3600),
    reason: json!({ "note": "check the deploy finished" }),
})
```

```mermaid
sequenceDiagram
    participant E as your executor
    participant R as agent-shift
    E->>R: the shift ends: WaitUntil(+2h, note)
    Note over R: shift recorded "waiting"<br/>a timer row for the agent<br/>no process holds anything
    Note over R: two hours pass, deploys happen
    R->>E: a new shift
    Note over E: source "timer"<br/>reason {"note": "check the deploy finished"}
```

**What the agent sees** two hours later: `source: "timer"` and the note it left itself. Restoring fuller context (what it was doing, which files) is your executor's job; the note is the agent's message to its future self.

Each agent has one such timer: a later `WaitUntil` moves it rather than adding another. Other wakes still reach the agent meanwhile; if a ticket arrives after an hour, the agent runs then too.

## 6. An approval with a deadline

**You want:** the agent to ask a human before refunding, wait as long as two days, and act on the answer, or chase if nobody answers.

The shift ends asking:

```rust
Ok(Outcome::WaitForSignal {
    key: "approval:refund-812".into(),
    timeout: Some(Duration::from_secs(48 * 3600)),
})
```

Your application's "Approve" button, after checking who is asking:

```rust
runtime.signal("approval:refund-812", &json!({ "approved": true })).await?;
```

```mermaid
sequenceDiagram
    participant E as your executor
    participant R as agent-shift
    participant H as a human, through your app
    E->>R: the shift ends: WaitForSignal("approval:refund-812", 48h)
    Note over R: a wait row, open
    alt the human answers in time
        H->>R: signal("approval:refund-812", {"approved": true})
        R->>E: a new shift, source "signal"
    else 48 hours pass with no answer
        R->>E: a new shift, source "timeout"
    end
```

**What the agent sees:**

| Case | `source` | `reason` |
|---|---|---|
| answered | `signal` | `{"wait": "approval:refund-812", "payload": {"approved": true}}` |
| no answer in time | `timeout` | `{"wait": "approval:refund-812"}` |

So the agent's code is a plain `match` on `wake.source`: act on the payload, or send a reminder and wait again. A signal sent before the wait began is kept and delivered the moment the agent starts waiting.

---

## 7. The agent reminds itself

The scenarios so far are set by your application. Here the **agent decides**, during its work, when it should come back: "remind me to follow up with this customer in three days".

An agent in a sandbox cannot call agent-shift. You give it a tool (for example an MCP tool named `schedule_wake`), apply your own rules first, and call agent-shift on its behalf:

```rust
// Inside your tool's handler, for the agent running this shift:
match runtime
    .wake_at(
        &Timer::new("support-1", "follow-up-812", in_three_days)
            .reason(json!("ask whether the refund arrived")),
    )
    .await
{
    Ok(()) => { /* tell the agent: set */ }
    Err(Error::Limit(limit)) => { /* tell the agent: refused, limit.code() */ }
    Err(e) => return Err(e),
}
```

```mermaid
sequenceDiagram
    participant A as the agent (in its shift)
    participant T as your tool
    participant R as agent-shift
    A->>T: schedule_wake("follow-up-812", in 3 days, "ask whether the refund arrived")
    T->>T: your own rules first
    T->>R: wake_at(...)
    R-->>T: ok, or refused with a code
    T-->>A: "set", or "refused: too_far_ahead"
    Note over R: three days later
    R->>A: a new shift, source "self", reason "ask whether the refund arrived"
```

**What the agent sees** when it comes due: `source: "self"` and its own note. The `self` source lets your gate treat self-caused shifts more strictly than ones caused by customers, if you want.

Setting the same key again **moves** the reminder rather than adding a second one: an agent that changes its mind does not pile up reminders.

## 8. The agent checks something until it is done

"Check this pull request every hour until it merges." The agent sets a recurring schedule of its own, with an end, and cancels it when the job is done.

```rust
runtime.schedule_for(
    &Schedule::every("reviewer-1", "check-pr-42", Duration::from_secs(3600))
        .count(24)
        .reason(json!("check PR 42; CI was red")),
).await?;

// Later, in a shift that finds the PR merged:
runtime.cancel_self("reviewer-1", "check-pr-42").await?;
```

```mermaid
sequenceDiagram
    participant A as reviewer-1
    participant R as agent-shift
    A->>R: schedule_for(every hour, at most 24 times)
    loop every hour
        R->>A: shift, source "self", "check PR 42; CI was red"
        A->>A: still open: nothing to do
    end
    A->>R: the PR merged: cancel_self("check-pr-42")
    Note over R: no more ticks
```

`self_schedules("reviewer-1")` lists what the agent has set for itself, so you can show it to the agent ("you have these reminders"). An agent sees and cancels **only its own**; your application's schedules for it are out of its reach.

### The limits on what an agent may set

An agent that schedules itself can cause runs with no outside event at all, and a prompt-injected agent could try to schedule itself constantly. So an agent's own requests are held to limits, whatever your gate says. Yours are not.

| Limit | Default | Refused with |
|---|---|---|
| Timers and schedules an agent has at once | 10 | `self_schedule_limit` |
| Shortest time between ticks of its schedule | 15 minutes | `interval_too_short` |
| A recurring schedule must end: a count or an end time | required | `no_end` |
| Latest end of its schedule (one with only a count ends then) | 30 days | `too_far_ahead` |
| Latest one-off timer | 90 days | `too_far_ahead` |
| A key your application already uses for this agent | | `key_in_use` |

Pass the code back to the agent as the tool's answer; it is written to be read by one. Change the defaults with `Config::self_limits`.

---

## When a tick meets other work

Clock wakes are ordinary wakes, so everything that applies to wakes applies to them.

**A tick and a ticket arrive together.** Wakes for one agent within the merge window (5 seconds by default, never more than a minute after the first) become one shift. The agent sees both:

```text
shift.wakes = [
  { source: "schedule", reason: {"report": "daily digest"}, key: "schedule:daily-digest@…" },
  { source: "ticket",   reason: {"ticket": 812},           key: "ticket-812" },
]
```

**A tick comes while the agent is running.** It never interrupts the running shift, and two shifts never run for one agent. The tick waits, and a new shift starts right after the current one ends.

**The agent is paused.** `pause(agent, reason)` keeps every tick, timer and signal as a waiting wake, and runs nothing. `resume(agent)` runs one shift that sees all of them.

```mermaid
sequenceDiagram
    participant S as schedule, hourly
    participant R as agent-shift
    participant E as executor
    Note over R: pause("reporter-1", "on holiday")
    S->>R: 10:00 tick (kept)
    S->>R: 11:00 tick (kept)
    Note over R: resume("reporter-1")
    R->>E: one shift with both ticks
```

(While paused, a `Skip` schedule's ticks are still turned into wakes and kept: pausing is not downtime. Missed-tick rules only apply when no process ran at all.)

## Your gate decides every shift

A schedule makes a wake; it does not force a run. Before each shift your gate answers:

| The gate says | What happens to the tick |
|---|---|
| `Allow` | the shift runs |
| `Refuse { reason }` | no run; the tick counts as answered, and the refusal is on record with your reason. The next tick comes as usual |
| `RetryAt { at, reason }` | no run now; the tick waits and is part of the agent's next shift, at that time or sooner if another wake comes |

So a budget, quiet hours, or a provider's rate limit are enforced in one place for every source, clock or not. The `budget_gate` example shows a refusal on record.

## Through restarts and deploys

Every schedule, timer and wait is a row in your Postgres. Nothing is held in memory, so a deploy, a crash or a restart changes none of the scenarios above: the next process to start picks up where the last left off, applying the backfill rule to anything it missed. Two processes never fire a tick twice. See [operations](operations.md) for the tests behind each of these.

## See it run

```sh
docker compose up -d --wait
cargo run --example scheduled_report      # scenario 2: three ticks, then the schedule ends
cargo run --example approval -- ask       # scenario 6: the agent waits for approval; the process exits
cargo run --example approval -- approve   # another process answers; the agent runs with the payload
cargo run --example budget_gate           # the gate refuses once the budget is spent
```
