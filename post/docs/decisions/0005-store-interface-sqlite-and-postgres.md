# ADR 0005: One store interface, with SQLite and Postgres behind it

- **Status:** Accepted
- **Date:** 2026-10-03

## Context

Self-hosting should need nothing but the binary. A hosted deployment needs several server processes sharing one database. The two stores differ in locking and in how a process learns that new rows have arrived.

## Decision

We will put all durable state behind one small store interface, with two implementations:

- **SQLite**, the default. One file, no server.
- **Postgres**, for several server processes and for hosting.

The first milestone ships SQLite only. Postgres follows once the interface has been exercised.

## Consequences

- A stranger can run agent-post with one command.
- Every query exists twice and the full test suite must pass on both stores.
- The interface is shaped by what both can do well. Features that only one database offers are used only as optimisations behind the interface.
