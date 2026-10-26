# Changelog

Every change worth knowing about, newest first. The format follows [Keep a Changelog](https://keepachangelog.com), and versions follow [Semantic Versioning](https://semver.org): before 1.0, a minor version may change the API.

## Unreleased

Nothing is released yet. What exists, by milestone:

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
