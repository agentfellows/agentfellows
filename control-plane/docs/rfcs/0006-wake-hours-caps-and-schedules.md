# RFC 0006: Wake hours, wake caps, schedules and the shift hook

**Status:** Accepted, 2026-10-25, by the maintainer, each question as recommended; built on 2026-10-25.

## Summary

The server wakes agents through agent-shift (RFC 0004), but an application that lets its agents start work on their own needs four things more: a switch and working hours for woken work, a cap on what woken work spends in a day and a week, schedules that wake an agent at set times, and a way to decide, when a shift starts, what its runs are. This RFC adds each to the project, as data, so an application stops running its own agent-shift.

## Why

An application's agents are woken by events (a story assigned, a report to review, a schedule's tick). Today it must run agent-shift itself to keep them within the hours its people work, within what it will spend unattended, and on schedules, and then ask the server for each run. Each of those is the same for every application, so each belongs here. What a woken run does is the application's: whether the work is still there, which piece of work it is, what it may spend. The server asks.

## Design

```mermaid
sequenceDiagram
    participant A as the application
    participant S as fella-server
    participant G as agent-shift
    A->>S: POST /v1/wakes {agent_id, task or prepare, labels, key}
    S->>G: wake, in the request's transaction
    Note over G: wakes of one agent within 5 s merge into a shift
    G->>S: gate: wakes on? within the hours? caps? the agent's pre-flight
    S-->>G: allow, retry at the next opening, or refuse
    G->>S: run the shift
    S->>A: POST hook {shift, wakes} (a prepare wake only), signed
    A-->>S: {runs: [{task, labels, budget_usd, tier}]} or {skip: why}
    S->>S: each run asked for and followed to its end, one at a time
```

1. **The switch and the hours.** A project's wake settings, `GET` and `PUT /v1/wake-settings` (`wakes:read`, `wakes:write`): `on`, `time_zone`, `from` and `to` (local times), `days` (1 Monday to 7 Sunday). Off, the gate refuses a shift ("woken work is off"); outside the hours it retries the shift at the next opening, its wakes kept. A new project's wakes are on at all hours, as today.
2. **The caps.** `daily_cap_usd` and `weekly_cap_usd` on the same settings, counted from the runs a shift asked for (each carries the label `woken`) in UTC days and weeks. Spent, the gate retries the shift at the first opening after the cap resets. None is no cap.
3. **Schedules.** `GET /v1/schedules`, `PUT /v1/schedules/{key}` and `DELETE /v1/schedules/{key}` (`wakes:read`, `wakes:write`): an agent, a cron line (five fields), a time zone, and the wake each tick sends (task or prepare, labels). A schedule is agent-shift's, so a tick missed while the server was down is sent once on its return; ticks that waited together, as outside the hours, merge into one shift.
4. **The shift hook.** A wake or schedule may say `prepare: true` and carry `data` (any JSON, the application's) in place of a task. When such a shift is allowed, the server posts the shift's wakes to the project's hook, `PUT /v1/shift-hook` with a `url`, signed with the project's webhook secret as webhook tools are. The application answers the runs to ask for, each a task with labels, a budget and a tier, or `skip` with why. The server asks for each in order, through pre-flight, and follows it to its end before the next; the shift is done when every run is. No answer within 30 seconds, or not a 2xx, and the shift is retried as agent-shift retries a failed one. A shift of plain wakes needs no hook: its task is the wakes' tasks, numbered, as today.
5. **What is recorded:** `wake_settings.set`, `schedule.set` and `schedule.removed`, and the shift's events as now: `shift.refused`, `shift.deferred` with until when, `shift.started` and `shift.ended` with the runs, so an application's copy learns of them from the event webhook (RFC 0005).

## Not in this RFC

Wakes from outside events (a page changed, a mail arrived): an application wakes an agent with `POST /v1/wakes` when it sees one. Per-group hours: one set of hours a project.

## Questions

Answered on 2026-10-25, each as recommended.


1. **The hook at shift time, or the application deciding at wake time?** Recommended: at shift time. A shift may start hours after its wakes (outside the hours, a cap reset), and only then is it known whether the work is still there.
2. **Caps counted from the label `woken`,** not a budget the application sets? Recommended: a setting, with the label so lists and budgets can see the runs too.
3. **Off refuses, outside the hours defers?** Recommended: yes. Wakes sent while woken work is off are not wanted later; wakes outside the hours are.

## Later

On 2026-11-12, a wake may say a person waits on it (`present` on `POST /v1/wakes`), as one pressing a button that runs an agent now does. Its shift is not held by the hours for woken work, as a room's answer is not; the switch and the caps still hold it. A shift is one run, so the agent's wakes put off before it go with it.
