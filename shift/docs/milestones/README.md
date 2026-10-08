# Milestones

| Milestone | Theme | Status |
|---|---|---|
| [M0: Face](m0-face.md) | Repository, design records | ✅ Done |
| [M1: Core](m1-core.md) | Wakes, merged bursts, one shift per agent, gate, executor, records, on Postgres | ✅ Done |
| [M2: Waits and schedules](m2-waits-and-schedules.md) | Durable waits for signals and times, cron schedules, self-scheduling | ⚪ Planned |
| [M3: Control](m3-control.md) | Pause, resume, cancel, queries over the records | ⚪ Planned |
| [M4: Comparison and public release](m4-comparison-and-release.md) | First real use, hands-on comparison, examples, `v0.1.0`, public | ⚪ Planned |
| [M5: SQLite and fairness](m5-sqlite-and-fairness.md) | SQLite for one process, fairness, caps per group, `v0.2.0` | ⚪ Planned |

Milestones carry no dates. Each is done when its exit criteria can be demonstrated.

M1 was built in Go on DBOS, which is now the reference. From M2 on, milestones are built in Rust ([ADR 0007](../decisions/0007-rust-as-implementation-language.md)), starting with the M1 scope again, proven against the Go version.
