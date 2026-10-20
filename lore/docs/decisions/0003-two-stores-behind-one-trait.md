# ADR 0003: Two stores behind one trait: Postgres and SQLite

- **Status:** Accepted; forcing row-level security superseded by [ADR 0005](0005-row-level-security-binds-the-application.md)
- **Date:** 2026-10-20

## Context

Applications that run agents come in two shapes. A server already has a database, usually Postgres, and wants memory written in the same transaction as its own changes: an episode with the end of its run, a lesson with the review that taught it. A single agent or a tool on a laptop has no server, and wants one file and nothing to install.

Memory's data is small: short records, at most a few thousand per scope. A separate database system, for vectors or graphs, would be one more thing for every adopter to run, back up and secure.

## Decision

We will define one `Store` trait and build two stores in the first release:

- **Postgres** (`PgStore`, and `PgTx` inside the application's own transaction). The schema is installed by the application's migration as the owning role; the application's role may select, insert and update, never delete. Row-level security is the second lock on isolation: each operation sets the scopes its transaction may see, and the policies hide every other scope, even from a query that forgot to name them. The policies are forced, so they apply to the tables' owner too.
- **SQLite** (`SqliteStore`), compiled in with full-text search. SQLite has no row-level security; isolation rests on every query naming its scopes.

Both are features of the one crate, on by default. The behaviours every store must have are tested once and run on both.

## Consequences

- An adopter on Postgres needs nothing new to run, and memory is in their existing backups.
- Trying agent-lore needs no server at all.
- A third store, if one is ever needed, implements the same trait and passes the same tests.
- Features available on only one store (Postgres transactions) are offered as that store's own types, not through the trait.
