# RFC 0038: Timers, waits and signals

**Status:** Proposed and built, 2026-11-20. Builds on [RFC 0006](0006-wake-hours-caps-and-schedules.md) and [RFC 0037](0037-the-scheduler-seam.md).

## Summary

An application could wake an agent now (`POST /v1/wakes`) or on a cron line (`PUT /v1/schedules/{key}`), and an escalation could wake one when a person answers. It could not wake an agent once at a set time, or when something it waits for happens, though agent-shift, the library the server schedules with, has both: timers, and waits that a signal ends. This RFC gives them to applications through `/v1`, held in the database like every wake, so they outlast restarts and deploys.

## Timers

`PUT /v1/timers/{key}` with `agent_id`, `at` (an RFC 3339 time) and a task, or `prepare` for the shift hook. When the time comes, the agent is woken like any other wake: merged into its next shift and held to the wake settings. Setting a key again moves the timer; `DELETE` removes it; `GET /v1/timers` lists those that have not come, soonest first. A timer whose time passed while the server was down wakes its agent on its return.

Each is one of agent-shift's timers under the key `timer:<project>:<key>`, and is kept in `agent_runtime.timers` too, so a project lists its own, as schedules are.

## Waits and signals

`PUT /v1/waits/{key}` with `agent_id`, what the agent is to do when the signal comes (a task, or `prepare`), and, optionally, `timeout_seconds` and a `timeout_task`. `POST /v1/signals/{key}`, with optional `data`, ends the wait: the agent is woken with the wait's task and the signal's data, and the wait's labels. If the timeout comes first, the agent is woken with the timeout task, or the task told that no signal came. A signal sent before its wait is kept, and the wait takes it as soon as it begins, so the order in which an application sets a wait and an outside system signals does not matter. `GET /v1/waits` lists a project's waits with how each stands: `waiting`, `signalled` or `timed_out`.

Sending a signal needs the scope `signals:send`, so a key given to an outside system, such as a deploy pipeline, may signal and do nothing else.

### How a wait is built

agent-shift opens a wait only as a shift ends (`Outcome::WaitForSignal`). So setting a wait asks for a shift on the wait's own lane, `wait:<key>`, that runs nothing and ends waiting for agent-shift's key `wait:<project>:<key>`. The scheduler seam gains what this needs: `Ended::Wait` for a worker's work that ends waiting, `Intake::signal` to send a signal in the caller's transaction, and `Scheduler::set_once` and `remove_once` for timers.

The shift that opens a wait has no pre-flight to hear and is allowed at once. The signal, or the timeout, then asks for the agent's work on the same lane, with agent-shift's reason `{"wait", "payload"}`. Before the gate and the run see it, the server turns that into what the wait asked for, from `agent_runtime.waits`: the task, with the signal's data added, the labels, and `data` as `{wait, data, signal, timed_out}` for a shift hook. A wait's work runs on its own lane, so it runs beside the agent's other work, under the agent's own limit.

### Limits of this first step

- A wait removed while it is open stays open in agent-shift until its signal or timeout, which then wakes nothing. Until then, its key cannot be waited on by another agent.
- A signal no wait takes is kept until one does; there is no way yet to take back a kept signal.
- Like a schedule's ticks, a timer's and a wait's work takes a place under its agent's limit, not yet under its project's or its model's.
- An agent cannot yet set its own timer or wait through a tool; agent-shift's `wake_at` and `schedule_for` are the way when it can.
