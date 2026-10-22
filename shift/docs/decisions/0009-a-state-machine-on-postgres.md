# ADR 0009: A state machine on the application's Postgres, without a workflow engine

- **Status:** Accepted
- **Date:** 2026-10-08
- **Supersedes:** [ADR 0004](0004-built-on-dbos.md), [ADR 0006](0006-the-engine-owns-its-pool.md)

## Context

The Go version is built on DBOS Transact ([ADR 0004](0004-built-on-dbos.md)). DBOS did what was needed, but agent-shift had to work around it repeatedly: two queues because one cannot both deduplicate and partition, a separate connection pool because DBOS closes the one it is given ([ADR 0006](0006-the-engine-owns-its-pool.md)), a pinned version because recovery is tied to the binary, delayed child workflows for deferral, wakes kept in agent-shift's own table because the debouncer keeps only the latest input, and every shift's state held twice, in DBOS's tables and agent-shift's.

Since agent-shift is a scheduler, not a workflow engine ([ADR 0008](0008-a-scheduler-not-a-workflow-engine.md)), its state fits in its own rows. Databases are used this way by well-known job systems: rows with a state and a time, taken with `SELECT ... FOR UPDATE SKIP LOCKED`, held with leases.

A spike on 2026-10-08 built the core this way in Rust ([spike record](../spikes/0001-rust-state-machine.md)). It passed tests for merging, rollback, keys, one shift per agent and the cap; a worker killed mid-run and at each of four step boundaries; a worker that stopped renewing its lease; Postgres restarted mid-shift; and a stress test of three workers killed at random 24 times. Removing each safeguard in turn made a test fail.

## Decision

agent-shift's state is its own tables in the application's Postgres, with no workflow engine.

- A wake writes its row and sets the agent's due time, in the caller's transaction.
- A claim is one transaction, taken one at a time under an advisory lock. It takes over a shift whose lease has expired, or starts a shift for the agent due longest with no shift running, answering all its wakes.
- A running shift holds a lease and renews it. Another worker takes over a shift whose lease has passed, on the next attempt.
- An outcome is recorded only by the attempt that holds the shift. A unique index keeps a second running shift for one agent out of the database.

Every state agent-shift adds is tested the same way: kill points at its step boundaries, its invariants in the stress test, and a mutation check for each safeguard.

## Consequences

- None of the DBOS workarounds is needed. Recovery does not depend on the version of the code, because no code is replayed.
- Any worker recovers a dead worker's shift after its lease. The price: a worker that stalls past its lease can still be running when another takes over, so the executor can run twice at once. Outcomes are still recorded once, and the shift's key makes the repeat harmless. Stopping the executor when its lease cannot be renewed will narrow the window; the spike does not do this yet.
- agent-shift owns the correctness of its recovery. The tests are what show it.
- Claims are taken one at a time across workers, each in a few milliseconds: enough for agents, whose shifts last seconds or longer, not for a general job queue.
