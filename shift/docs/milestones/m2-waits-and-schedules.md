# M2: Waits and schedules

- **Status:** ✅ Done (2026-10-09)
- **Goal:** An agent can wait days for an approval or a time, run on a schedule, and set its own timers and schedules within limits, through restarts and deploys.

## Scope

In: the `waiting` outcome with a signal or a time, `Signal`, wait timeouts, schedules with a time zone and a backfill choice, adding and removing schedules while running, self-scheduling (`WakeAt`, `ScheduleFor`, `SelfSchedules`, `CancelSelf`) with its limits.

Out: pause, cancel.

## Exit criteria

- [x] A shift ends waiting for `approval:x`. The process is killed and rebuilt. `Signal("approval:x", …)` wakes the agent with the payload (`waits.rs`: `a_wait_outlives_its_process_and_a_signal_wakes_the_agent`)
- [x] A wait with a timeout wakes the agent with source `timeout` when no signal comes (`a_wait_times_out`)
- [x] "Wake me in N seconds" wakes the agent N seconds after it was asked, across a restart (`wait_until_wakes_the_agent_then_across_a_restart`)
- [x] A schedule with backfill `skip` drops ticks missed during downtime; with `all` each missed tick wakes the agent once (`schedules.rs`: `backfill_skip_drops_missed_ticks`, `backfill_all_wakes_once_for_each_missed_tick`)
- [x] A schedule tick never wakes an agent twice, with two processes running (`two_workers_never_fire_a_tick_twice`)
- [x] A one-off timer set by an agent during a shift wakes it at that time with source `self` and its note as the reason; setting the same key again moves the timer instead of adding one (`an_agents_own_timer_wakes_it_with_its_note_and_moves_by_key`)
- [x] An agent-set schedule with a count of 3 wakes the agent exactly three times, across a restart, and never after (`an_agents_schedule_with_a_count_wakes_it_exactly_that_often`)
- [x] Over the limit, an agent's next self-set schedule is refused with `self_schedule_limit`; an interval under the minimum with `interval_too_short`; a recurring schedule without an end with `no_end` (`an_agents_requests_over_the_limits_are_refused`, which also checks `too_far_ahead` and `key_in_use`)
- [x] An agent cancels its own schedule and is not woken by it again (`an_agent_cancels_its_own_and_sees_only_its_own`)

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Waits and signals | `agent-shift` (`wait.rs`, `runtime.rs`) | [RFC 0001](../rfcs/0001-shift-model-and-guarantees.md), [RFC 0002](../rfcs/0002-rust-core.md) T9, T10 |
| Schedules | `agent-shift` (`clock.rs`, `cron.rs`) | [RFC 0002](../rfcs/0002-rust-core.md) T2, T11 |
| Self-scheduling and its limits | `agent-shift` (`clock.rs`, `schedule.rs`) | [RFC 0001](../rfcs/0001-shift-model-and-guarantees.md) |

Explained, with diagrams, in [waits and schedules](../waits-and-schedules.md). Mutation-checked: dropping the grace for `skip`, not counting down a schedule's count, cancelling the application's schedules from `cancel_self`, not counting an agent's own, not taking a kept signal, not promoting timeouts, and removing both the claim lock and the tick key from promotion each make a test fail. Removing only one of the last two does not: each alone prevents a double tick.
