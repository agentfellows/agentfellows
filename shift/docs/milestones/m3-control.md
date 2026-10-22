# M3: Control

- **Status:** ✅ Done (2026-10-09)
- **Goal:** The application can stop an agent, or one of its shifts, at once, and see what every agent's shifts did.

## Scope

In: pause and resume, cancel with the executor's stop, queries over the records.

Out: fairness between agents and caps per group, which move to [M5](m5-sqlite-and-fairness.md) for v0.2. A user interface: the records are for the application to show.

## Exit criteria

- [x] A paused agent keeps its wakes and runs no shift; resuming runs one shift answering all of them (`control.rs`: `a_paused_agent_keeps_its_wakes_and_resuming_answers_them_in_one_shift`)
- [x] Cancelling a running shift calls `Executor.Stop` within a second, and records `cancelled` (`cancelling_a_running_shift_stops_it_within_a_second`, with the worker in another process on a 30-second lease)
- [x] The records answer: which wakes did this shift answer, what did the gate decide, how did it end (`the_records_say_what_each_shift_answered_and_how_it_ended`)
- [x] RFC 0002 accepted (2026-10-09)

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Pause, resume, cancel | `agent-shift` (`control.rs`, `runtime.rs`) | [RFC 0002](../rfcs/0002-rust-core.md) T12, T13. The RFC 0004 once planned was not needed: RFC 0002 designs both transitions |
| Queries over the records | `agent-shift` (`control.rs`) | [RFC 0002](../rfcs/0002-rust-core.md) |

Explained, with diagrams, in [control and records](../control.md). Also tested: a forged cancel notification stops nothing. Mutation-checked: without the cancel's nudge the stop comes only at the next renewal and the one-second test fails; a claim that ignores `paused` fails the pause test.
