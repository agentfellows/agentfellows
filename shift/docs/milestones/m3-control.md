# M3: Control

- **Status:** ⚪ Planned
- **Goal:** The application can stop an agent, or one of its shifts, at once, and see what every agent's shifts did.

## Scope

In: pause and resume, cancel with the executor's stop, queries over the records.

Out: fairness between agents and caps per group, which move to [M5](m5-sqlite-and-fairness.md) for v0.2. A user interface: the records are for the application to show.

## Exit criteria

- [ ] A paused agent keeps its wakes and runs no shift; resuming runs one shift answering all of them
- [ ] Cancelling a running shift calls `Executor.Stop` within a second, and records `cancelled`
- [ ] The records answer: which wakes did this shift answer, what did the gate decide, how did it end
- [ ] RFC 0002 accepted

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Pause, resume, cancel | `agent-shift` (runtime) | RFC 0004 (to write) |
| Queries over the records | `agent-shift` (runtime, schema) | [RFC 0002](../rfcs/0002-rust-core.md) |
