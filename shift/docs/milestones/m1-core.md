# M1: Core

- **Status:** ✅ Done (2026-10-08)
- **Goal:** Events wake agents, bursts merge, an agent never runs twice at once, the gate is asked every time, and nothing is lost when the process dies.

## Scope

In: the public package, `Wake` (with and without the caller's transaction), merging, the partitioned queue and the cap, claiming wakes, the gate, the executor, outcomes `done` and `failed`, the records, `MigrationSQL`, Postgres.

Out: waits, schedules, pause, cancel, SQLite.

## Exit criteria

- [x] A wake written in a transaction that rolls back leaves no wake and no shift
- [x] Ten wakes for one agent within the merge window produce one shift, which sees all ten reasons
- [x] Twelve wakes for four agents never run two shifts for one agent, and never more than the cap
- [x] A refusal from the gate is recorded with its reason, and the executor is not called
- [x] Killing the process during a shift: on restart the shift resumes, the executor is called again with the same key, and the outcome is recorded once
- [x] Rebuilding the binary with an unchanged version, then restarting, resumes pending shifts
- [x] Postgres restarted in the middle of a shift: the shift finishes exactly once, its executor sees the same key, and a `Wake` made while the database was down returns an error and leaves nothing behind
- [x] The runtime role has no right to create or alter anything, and every test passes under it
- [x] Stopping agent-shift leaves the application's pool open ([ADR 0006](../decisions/0006-the-engine-owns-its-pool.md))

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Public API and configuration | `shift` | [RFC 0001](../rfcs/0001-shift-model-and-guarantees.md) |
| Engine wrapper | `internal/engine` | [ADR 0004](../decisions/0004-built-on-dbos.md) |
| Records and schema | `internal/store` | [RFC 0001](../rfcs/0001-shift-model-and-guarantees.md) |
| Crash and rebuild tests | `internal/engine` | [ADR 0004](../decisions/0004-built-on-dbos.md) |
| CI with Postgres, an owner role and a restricted runtime role | `.github/workflows` | [ADR 0003](../decisions/0003-library-first.md) |
