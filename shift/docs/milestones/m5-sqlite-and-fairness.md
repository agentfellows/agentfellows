# M5: Lanes, limits and SQLite (v0.2)

- **Status:** 🟡 In progress
- **Status note:** lanes and keyed limits built on 2026-11-19 (RFC 0003); the `Store` seam and SQLite next
- **Goal:** an agent's pieces of work run side by side in lanes, capacity is held by keyed limits and shared fairly, and agent-shift runs in one process on a SQLite file.

## Scope

In: lanes, keyed limits (per agent, per group, per any key the application names), priority and turns between lanes, a `Store` seam, SQLite for one process.

Out: a server mode.

## Exit criteria

- [x] Two wakes for one agent on two lanes run together; two on one lane merge (RFC 0003)
- [x] With an agent limited to 3, a fourth shift waits, the records name the limit, and it starts when one ends
- [ ] SQLite passes the M1 and M2 tests that apply to one process, and the README states which guarantees differ
- [ ] With more agents waiting than the cap allows, the agent that has waited longest starts first
- [ ] A cap per group of agents is never exceeded
- [ ] `v0.2.0` is tagged

## Work items

| Item | Package | Governing doc |
|---|---|---|
| SQLite | `agent-shift` (runtime, schema) | RFC 0003 (to write) |
| Lanes | `agent-shift` (wakes, runtime, schema) | [RFC 0003](../rfcs/0003-lanes-and-limits.md) |
| Keyed limits, priority, fairness | `agent-shift` (runtime) | [RFC 0003](../rfcs/0003-lanes-and-limits.md) |
