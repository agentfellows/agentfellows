# M3: Control

- **Status:** ⚪ Planned
- **Goal:** The application can stop an agent, or one of its shifts, at once, and share capacity fairly between agents.

## Scope

In: pause and resume, cancel with the executor's stop, caps per group of agents, fairness between agents, queries over the records.

Out: a user interface. The records are for the application to show.

## Exit criteria

- [ ] A paused agent keeps its wakes and runs no shift; resuming runs one shift answering all of them
- [ ] Cancelling a running shift calls `Executor.Stop` within a second, and records `cancelled`
- [ ] With more agents waiting than the cap allows, an agent that has waited longest starts first
- [ ] RFC 0002 accepted

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Pause, resume, cancel | `shift`, `internal/engine` | RFC 0002 (to write) |
| Fairness and group caps | `internal/engine` | RFC 0002 |
