# RFC 0037: The scheduler seam

**Status:** Proposed and built, 2026-11-19. Builds on [RFC 0035](0035-every-run-admitted.md) and [RFC 0036](0036-limits-for-models-and-the-machine.md).

## Summary

The server ran agent-shift directly: its gate and executor were agent-shift's traits, its listings read agent-shift's records and, in three places, its tables. A different scheduler, should one Postgres ever be outgrown, would have meant changing the server throughout. Now the server talks to a scheduler through one module, `scheduler`, and agent-shift is the one implementation behind it. What any scheduler must do is written down as tests that run against agent-shift in CI.

## The seam

1. **Asks.** The server hands a scheduler asks: an agent, a source, a reason (the server's own JSON), an optional key, a lane, the limits the work takes a place in, a priority, and how asks that come together merge.
2. **The intake.** An ask is written in the transaction of the change it answers, so a change and the work it asks for are kept or lost together. The `Intake` trait does that write. agent-shift's intake writes into its own tables in the server's database; a scheduler elsewhere would read asks from an outbox its intake writes in that transaction. The server uses agent-shift's intake unless another is installed at start (`install_intake`), because its ten callers write asks deep inside their own transactions with no scheduler at hand.
3. **The `Scheduler` trait,** for everything else: limits (set, remove, list), each lane's state with the limit it waits for, asking the gate again, the latest work and asks of an agent, and work on a cron (`Repeat`).
4. **The `Worker` trait,** the server's side: `decide` (the agent's pre-flight: allow, refuse, or retry at a time), `run` (harmless to repeat after a crash, under the same key), and `stop` (when the scheduler drops the work). The scheduler gives it `Work`: a key, the agent, the lane, the attempt, and the asks it answers.

Nothing outside `scheduler` names agent-shift, except installing its tables at `migrate`, which is the implementation's own.

## The contract

`tests/scheduler.rs` starts a scheduler with a probe for a worker and checks, through the seam alone:

- asks that come together are one piece of work, and a second ask with a waiting key asks for nothing more;
- a lane runs one piece of work at a time, and lanes run side by side;
- every limit holds, an agent's and a keyed one across agents, and a waiting lane names the full limit;
- the most urgent goes first when places are short;
- the gate is heard: a refusal is recorded and nothing runs; work put off runs when the gate is asked again;
- work cut off by a crash, a scheduler dropped mid-work with nothing let go, runs again under its key, attempt 2, with the same asks;
- work and asks are listed, those of one source left out, and repeats are set and removed.

A scheduler built later passes these before the server uses it.

## Compatibility

No change to the API or the schema. `wakes::Runtime` is now `Arc<dyn Scheduler>`, and `wakes::Places` the seam's. agent-shift's start takes `scheduler::Settings` (places, merge, lease and poll).

## Not built

A second scheduler, and an outbox for one: not until one Postgres is outgrown (RFC-157's "no Hatchet adapter until scale needs one").
