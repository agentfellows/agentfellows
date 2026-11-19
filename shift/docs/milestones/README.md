# Milestones

| Milestone | Theme | Status |
|---|---|---|
| [M0: Face](m0-face.md) | Repository, design records | ✅ Done |
| [M1: Core](m1-core.md) | Wakes, merged bursts, one shift per agent, gate, executor, records, on Postgres | ✅ Done |
| [M2: Waits and schedules](m2-waits-and-schedules.md) | Durable waits for signals and times, cron schedules, self-scheduling | ✅ Done |
| [M3: Control](m3-control.md) | Pause, resume, cancel, queries over the records | ✅ Done |
| [M4: Comparison and public release](m4-comparison-and-release.md) | First real use, hands-on comparison, examples, `v0.1.0`, public | ⚪ Planned |
| [M5: Lanes, limits and SQLite](m5-sqlite-and-fairness.md) | Lanes (built), keyed limits, fairness, SQLite for one process, `v0.2.0` | 🟡 In progress |

Milestones carry no dates. Each is done when its exit criteria can be demonstrated.

M1 was first built in Go on DBOS, then rebuilt in Rust and proven against it with shared scenarios; the Go version was then removed (tag `go-reference`). Everything from M2 on is Rust ([ADR 0007](../decisions/0007-rust-as-implementation-language.md)), designed in [RFC 0002](../rfcs/0002-rust-core.md).
