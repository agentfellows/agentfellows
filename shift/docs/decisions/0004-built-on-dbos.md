# ADR 0004: Built on DBOS Transact, behind one package

- **Status:** Superseded by [ADR 0009](0009-a-state-machine-on-postgres.md)
- **Date:** 2026-10-06

## Context

Merging wakes, one shift per agent, durable waits and schedules all need durable execution: work that resumes after a crash from its last completed step. Writing that again is a project of its own. DBOS Transact is an open-source Go library that provides it on Postgres, with no extra server, and also queues with per-key limits, debouncing, signals, durable sleep and schedules.

Before this decision, DBOS v1.5.0 was tested on Postgres 18 with a separate owner role and a runtime role that could not create anything, killing the process in the middle of its work. It recovered interrupted workflows on restart, ran finished steps once and interrupted ones again, kept a sleep's deadline, woke a waiting workflow about 6 milliseconds after its signal, enqueued work inside a caller's transaction, and committed a write exactly once when the write and its checkpoint shared one transaction. It also showed four behaviours a library on top must handle:

1. **The default application version is a hash of the binary,** and recovery only resumes workflows of its own version. After any rebuild, a workflow waiting for a signal is stranded.
2. **A queue cannot have both a partition key and a deduplication ID,** so "one pending wake per agent" and "one shift per agent" cannot be one queue.
3. **Cancelling does not interrupt a running step.** It takes effect at the next step.
4. **Its schema migrations create indexes concurrently,** so they cannot run inside a transaction.

## Decision

We will build agent-shift on DBOS Transact. Every call to DBOS is made from one internal package, `internal/engine`, so the engine could be replaced without changing the public API.

agent-shift handles the four behaviours itself:

1. The application version is set explicitly, never derived from the binary.
2. Merging and running are two stages: a debounced workflow per agent, then a queue partitioned by agent.
3. Cancelling a shift calls the executor's stop before cancelling the workflow.
4. The schema is offered as SQL the application applies outside a transaction, with the runtime told not to migrate.

## Consequences

- Durability, queues, signals and schedules come from a maintained library, tested by others.
- agent-shift inherits DBOS's database support: Postgres, and SQLite, which DBOS v1.5.0 also supports and agent-shift has not yet tested.
- DBOS's own concepts (workflows, steps, queues) do not appear in agent-shift's public API.
- A DBOS upgrade can change behaviour that agent-shift relies on, so the four behaviours above get tests of their own.
