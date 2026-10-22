# M5: SQLite and fairness (v0.2)

- **Status:** ⚪ Planned
- **Goal:** agent-shift runs in one process on a SQLite file, and shares capacity fairly between agents.

## Scope

In: SQLite for one process, fairness between agents waiting for the cap, caps per group of agents.

Out: a server mode.

## Exit criteria

- [ ] SQLite passes the M1 and M2 tests that apply to one process, and the README states which guarantees differ
- [ ] With more agents waiting than the cap allows, the agent that has waited longest starts first
- [ ] A cap per group of agents is never exceeded
- [ ] `v0.2.0` is tagged

## Work items

| Item | Package | Governing doc |
|---|---|---|
| SQLite | `agent-shift` (runtime, schema) | RFC 0003 (to write) |
| Fairness and group caps | `agent-shift` (runtime) | [RFC 0002](../rfcs/0002-rust-core.md) |
