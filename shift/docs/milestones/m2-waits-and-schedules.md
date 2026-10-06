# M2: Waits and schedules

- **Status:** ⚪ Planned
- **Goal:** An agent can wait days for an approval or a time, run on a schedule, and set its own timers and schedules within limits, through restarts and deploys.

## Scope

In: the `waiting` outcome with a signal or a time, `Signal`, wait timeouts, schedules with a time zone and a backfill choice, adding and removing schedules while running, self-scheduling (`WakeAt`, `ScheduleFor`, `SelfSchedules`, `CancelSelf`) with its limits.

Out: pause, cancel.

## Exit criteria

- [ ] A shift ends waiting for `approval:x`. The process is killed and rebuilt. `Signal("approval:x", …)` wakes the agent with the payload
- [ ] A wait with a timeout wakes the agent with source `timeout` when no signal comes
- [ ] "Wake me in N seconds" wakes the agent N seconds after it was asked, across a restart
- [ ] A schedule with backfill `skip` drops ticks missed during downtime; with `all` each missed tick wakes the agent once
- [ ] A schedule tick never wakes an agent twice, with two processes running
- [ ] A one-off timer set by an agent during a shift wakes it at that time with source `self` and its note as the reason; setting the same key again moves the timer instead of adding one
- [ ] An agent-set schedule with a count of 3 wakes the agent exactly three times, across a restart, and never after
- [ ] Over the limit, an agent's next self-set schedule is refused with `self_schedule_limit`; an interval under the minimum with `interval_too_short`; a recurring schedule without an end with `no_end`
- [ ] An agent cancels its own schedule and is not woken by it again

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Waits and signals | `internal/engine`, `shift` | [RFC 0001](../rfcs/0001-shift-model-and-guarantees.md) |
| Schedules | `internal/engine`, `shift` | [RFC 0001](../rfcs/0001-shift-model-and-guarantees.md) |
| Self-scheduling and its limits | `shift`, `internal/engine` | [RFC 0001](../rfcs/0001-shift-model-and-guarantees.md) |
