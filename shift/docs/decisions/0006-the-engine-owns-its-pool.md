# ADR 0006: The engine owns its connection pool

- **Status:** Superseded by [ADR 0009](0009-a-state-machine-on-postgres.md)
- **Date:** 2026-10-06

## Context

agent-shift runs on the application's database ([ADR 0003](0003-library-first.md)). The simplest arrangement would give the engine the application's own connection pool. Tested on 2026-10-06, DBOS v1.5.0 closes the pool it was given when it shuts down, even a pool the caller created. Stopping agent-shift would then close the application's database connections.

## Decision

The application passes its pool to agent-shift. agent-shift copies that pool's settings and opens its own pool for the engine and for its own records: the same database, the same role. Stopping agent-shift closes only that pool.

A wake given the application's transaction is still written through that transaction, so it commits with the application's change. agent-shift's own record writes inside a shift use its own pool, which is the engine's pool, so they commit with the engine's checkpoint.

## Consequences

- Stopping agent-shift never affects the application's connections.
- agent-shift holds its own connections, about seven for one process on Postgres. The application's connection limit must allow for them.
- Exactly-once record writes still hold, because the records and the engine share a pool.
- If DBOS stops closing pools it did not create, this can be revisited.
