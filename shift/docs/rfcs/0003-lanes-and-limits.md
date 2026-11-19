# RFC 0003: Lanes and keyed limits

- **Status:** Accepted (2026-11-19). Lanes and keyed limits implemented; the `Store` seam is next
- **Created:** 2026-11-19
- **Component:** the Rust crate `agent-shift`: wakes, the claim, waits, timers, schedules, the records
- **Related:** [RFC 0001](0001-shift-model-and-guarantees.md), [RFC 0002](0002-rust-core.md), [ADR 0005](../decisions/0005-no-application-concepts.md), [ADR 0008](../decisions/0008-a-scheduler-not-a-workflow-engine.md), [M5](../milestones/m5-sqlite-and-fairness.md)

## Summary

One shift per agent is the right rule for an agent with one inbox, and the wrong one for an agent with several pieces of work. A support agent answering three customers should answer them at once, each in its own shift, while two messages from one customer still merge into one shift. This RFC adds **lanes**: a wake may name the piece of work it belongs to, each lane has at most one shift at a time, and an agent's lanes run side by side. A wake that names no lane uses the agent's own lane, so an application that never names one keeps one shift per agent. It then adds **keyed limits**: a key and a number of places, so that how many shifts run at once can be held per agent, per group, per model provider or per machine, with priority and turns between lanes.

## Motivation

- **One agent, several conversations.** A support agent with ten open tickets runs one shift at a time today. A customer waits behind every other customer's shift.
- **A person waiting behind scheduled work.** An agent whose morning report runs for twenty minutes cannot answer a person in that time.
- **The cap is all or nothing.** `max_shifts` holds every shift across every agent. Nothing holds one agent to three shifts, one group to five, or a local model, which answers one request at a time, to one.

The one-shift rule exists so that two runs never edit the same files, reply to the same customer or spend the same budget. Lanes keep that promise where it matters, for one piece of work, and drop it where it does not.

## Design

### Lanes (built)

- **A wake names its lane:** `Wake::new("support-1", "ticket").lane("ticket:812")`. A lane is text the application chooses; agent-shift never reads it. Empty, the default, is the agent's own lane.
- **A lane is what was an agent before.** `agent_shift.lanes (agent, lane, pending_since, due_at)` holds when each lane is due, with the merge window and limit applied per lane. The claim takes the lane due longest, of an agent not paused, with no shift running on it (`FOR UPDATE OF` the lane's row, `SKIP LOCKED`), under the one claim lock of RFC 0002.
- **One shift per lane, by the database:** the unique index `shifts_one_running` is on `(agent, lane)` where the shift is running.
- **Everything that wakes keeps its lane.** A shift's wakes are its lane's; a shift the gate put off carries its wakes to its lane's next shift; a wait opened by a shift wakes that shift's lane when signalled or timed out; a `WaitUntil` timer is one per lane; a timer or schedule may name a lane (`Timer::lane`, `Schedule::lane`), so a tick still being answered holds back the next.
- **Pause is the agent's.** A paused agent starts no shift on any lane; resuming makes each lane with wakes due at once. `recheck` makes every lane with wakes due.
- **The records say the lane:** `Shift::lane`, `ShiftRecord::lane`, `WakeRecord::lane`. `AgentRecord::running` lists every running shift, and `due_at` is the soonest lane's.
- **Schema version 3.** It adds `lanes` and a `lane` column (default `''`) to `wakes`, `shifts`, `waits`, `timers` and `schedules`, moves what was due on each agent to its own lane, and swaps the unique index. A release that reads `agents.due_at` would never start a lane's shift, so `OLDEST_READER` is raised to 3. No release had been tagged, so no installed copy runs version 2 code.

### Keyed limits (built)

- **A limit is a key and a number of places,** stored as data (`agent_shift.limits`) and changed without a restart: `Runtime::set_limit("model:local", 1)`, `remove_limit`, `limits`.
- **Every shift falls under its agent's key,** `agent:<agent>`, whose places default to `Config::agent_places` (none: only `max_shifts`) unless a limit on that key says otherwise.
- **A lane is given its other keys and its priority by the wakes that name them** (`Wake::limits`, `Wake::priority`) and keeps them for wakes that do not, so a signal or a timer runs under what the application last gave the lane.
- **Admission:** in the claim's transaction and under its lock, due lanes are looked at most urgent first, then due longest; a lane is taken only if each of its keys has a free place, and the shift holds a place in each (`shifts.limits`) until it ends. A lane passed over does not hold back those after it that fit.
- **The reason for a wait:** a lane passed over is marked with the full limit and its count (`agent:support-1 3 of 3`), read with `Runtime::lanes`, and cleared when it starts.
- **The worker loop no longer asks the database again at once while a due lane waits** for a place or for its running shift; a shift ending, a wake and a changed limit wake it.
- **Not built:** a rate per window (so many per minute). Rates on outside actions belong to the application's tool calls, not to shifts.
- **Next, a `Store` seam** separates the state machine from Postgres, so that M5's SQLite store is a second implementation rather than a fork.

## Alternatives considered

- **Hatchet.** Its concurrency keys, rate limits and worker slots are the model this RFC follows, and its names are kept close (a lane is a concurrency key with one place). It is a separate server in Go, with no Rust SDK; an application that embeds agent-shift would gain a service to run. Should one Postgres be outgrown, an application can move to it with little change of mind.
- **DBOS Transact.** A library on Postgres, and since 2026 on SQLite, with queues partitioned by key. General purpose: merged bursts, the gate and long waits for a person would be the application's to build.
- **One agent per piece of work.** An application could name an agent `support-1/ticket-812`. It loses pause per agent, the agent's records in one place, and every limit per agent.

## Security considerations

A lane is chosen by the application, never by an agent. An agent that could choose its lane could run beside itself without limit; the per-agent limit, once built, bounds that too. Self-scheduling (RFC 0002) keeps its limits per agent, across lanes.

## Implementation status

Lanes: built, with tests in `system-tests/tests/lanes.rs` (two lanes at once, merging on one lane, the agent's own lane, a signal back to its lane, schedules and timers on lanes, pause across lanes, and an agent due before version 3 moved to its own lane). Keyed limits and priority: built (schema version 4, which only adds), with tests in `system-tests/tests/limits.rs` (an agent at its limit waits and says why, a limit on an agent's key over the default, a shared limit across agents, the most urgent lane first, a signal under its lane's limits). The `Store` seam: next, in M5.
