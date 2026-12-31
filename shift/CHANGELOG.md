# Changelog

Every change worth knowing about, newest first. The format follows [Keep a Changelog](https://keepachangelog.com), and versions follow [Semantic Versioning](https://semver.org): before 1.0, a minor version may change the API.

## Unreleased

Nothing is released yet. What exists, by milestone:

### Fixed

- A stored schedule with neither a cron expression nor an interval is refused as damaged, not run every millisecond.
- A shift that waits until a time out of range fails, where it recorded an empty time.

### Forgetting an agent

- `forget_agent`: removes an agent and every record of it, in the application's own transaction, for an agent deleted for good. Refused while a shift of it runs.

### Reading schedules

- `Runtime::next_tick`: when a schedule next wakes its agent, whoever set it, for an application's pages.

### Keyed limits and priority (M5)

- `Runtime::set_limit`, `remove_limit` and `limits`: at most so many shifts at once among those under a key. Every shift falls under `agent:<agent>`, whose places default to `Config::agent_places`.
- `Wake::limits` and `Wake::priority` give a lane its keys and its urgency, kept for wakes that name none; the most urgent due lane starts first, then the one due longest, and a lane that does not fit no longer holds back those that do.
- `Runtime::lanes` and `LaneRecord`: each lane's due time, priority, limits, running shift and why it waits (`agent:support-1 3 of 3`); `ShiftRecord::limits`.
- Schema version 4, which only adds: `agent_shift.limits`, and limits, priority and the waiting reason on lanes and shifts.
- The worker no longer queries in a tight loop while a due lane waits for a place or for its running shift.

### Lanes (M5)

- `Wake::lane`: a wake names the piece of the agent's work it belongs to. At most one shift runs per lane, an agent's lanes run side by side, and a wake with no lane uses the agent's own, as before (RFC 0003).
- Waits, `WaitUntil` timers, and timers and schedules (`Timer::lane`, `Schedule::lane`) wake their lane; pause and resume, and `recheck`, cover every lane.
- `Shift::lane`, `ShiftRecord::lane` and `WakeRecord::lane`; `AgentRecord::running` lists every running shift.
- Schema version 3: `agent_shift.lanes`, a `lane` column on wakes, shifts, waits, timers and schedules, and the one-running index on `(agent, lane)`. `OLDEST_READER` is 3.

### Control (M3)

- `Runtime::pause` and `Runtime::resume`: a paused agent keeps its wakes and runs no shift; resuming runs one shift answering them all.
- `Runtime::recheck`: agents with wakes waiting are due at once, so a shift the gate put off is asked about again when the gate's answer may have changed.
- `Runtime::cancel`: a running shift is recorded cancelled at once, and the worker running it stops its executor within a second.
- `Runtime::shift`, `Runtime::shifts`, `Runtime::wakes` and `Runtime::agent`: the records, read back.

### Waits and schedules (M2)

- `Outcome::WaitForSignal` and `Outcome::WaitUntil`: a shift can end waiting for a signal, with a timeout, or until a time. `Runtime::signal`, and `signal` in the application's transaction.
- Timers and schedules: cron expressions in a time zone, or intervals, with a backfill choice.
- Self-scheduling: `wake_at`, `schedule_for`, `self_schedules`, `cancel_self`, held to limits.

### Core (M1)

- Wakes, in the application's transaction or their own; bursts merged into one shift; at most one shift per agent; a cap on all shifts.
- The `Gate` asked before every shift (allow, refuse, retry at a time) and the `Executor` that runs it, with a key stable across attempts.
- Leases, take-over and fencing, so a crash at any step loses nothing and records each outcome once.
- `migrate`, `migration_sql` and `grant_sql`: the schema installed by the owning role, rows granted to the application's role.
