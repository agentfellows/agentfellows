# RFC 0006: The Postgres store

- **Status:** Implemented (M5)
- **Created:** 2026-10-09
- **Component:** `server/src/store/db.rs`, `server/src/store/schema.rs`
- **Related:** [ADR 0005](../decisions/0005-store-interface-sqlite-and-postgres.md), [ADR 0006](../decisions/0006-built-to-be-hosted.md), [RFC 0001](0001-message-model-and-guarantees.md)

## Summary

How the same server runs on Postgres as well as SQLite, with several server processes on one database: one set of queries for both, a schema for each, and what changes when two processes write at once.

## Motivation

ADR 0005 puts all state behind one store, with SQLite for one binary and one file, and Postgres for several processes and for hosting. Writing every query twice would double the work and let the two drift apart, and the store already has about forty queries.

## Design

### One set of queries

The store's modules write each query once, in the SQL both databases accept, with numbered parameters (`?1`). Under them, a small `Db` type holds either a SQLite connection or a Postgres client and offers what the store needs: `execute`, `query`, `query_one`, `query_opt`, and `transaction`, which commits if the closure succeeds and rolls back if it fails. For Postgres, `?N` becomes `$N`. Rows come back as a small `Row` of cells, read by position with `text`, `int`, `bool` and their optional forms, so neither driver's types leak into the store.

The store still runs on tokio's blocking threads, one call at a time per process, as for SQLite. For Postgres, `Db` drives the asynchronous `tokio-postgres` client from that thread (`Handle::block_on`), the same client the maintainer's other projects use.

What both databases must share, and do:

| Feature | How |
|---|---|
| Times | Text, RFC 3339 in UTC with milliseconds, in both. Written that way they sort as text in time order, so comparisons are the same |
| Whole numbers | `INTEGER` in SQLite, `BIGINT` in Postgres; read as `i64` |
| Flags | Whole numbers, 0 or 1, in both (`to_channel`) |
| Upserts and `RETURNING` | Both accept the same `ON CONFLICT ... DO` and `RETURNING` forms, including a conflict on a partial index |
| Identities | `INTEGER PRIMARY KEY AUTOINCREMENT` in SQLite, `BIGINT GENERATED ALWAYS AS IDENTITY` in Postgres; inserts read the new value with `RETURNING` |

The schema is written for each database, version for version: SQLite's and Postgres's version 4 hold the same tables.

### Several processes on one database

SQLite has one writer, and one process. On Postgres, two server processes can serve the same namespace, and these rules keep the guarantees:

- **Deduplication.** Two sends with one key at once: both may pass the first check; the second insert then breaks the unique `(namespace, dedup_key)`, and that send returns the first message as a duplicate. One message, as RFC 0001 promises.
- **Deliveries.** One message's deliveries are written in its own transaction, under the primary key `(namespace, address, message_seq)`, so each inbox gets each message once.
- **Wakes.** A delivery joins its address's open wake with one upsert on the unique open wake, so two processes cannot open two. Emitting is one `UPDATE ... RETURNING` per pass, which hands each wake to one process only. Posting a wake first moves its next attempt 30 seconds on, as a lease, so a second process does not post it at the same moment.
- **Rate limits** are counted in the send's transaction; two processes sending at the same instant can each pass a count at the limit, so a limit can be passed by one message per process. Acceptable for a limit on loops and floods.
- **Thread order** is the order of `seq`, from one sequence: the order messages were accepted, across processes.

### Choosing a database

`--db` takes a file path for SQLite, or a `postgres://` URL. The schema is brought up to date at start, under a lock (`pg_advisory_lock`) so that two processes starting together do not both migrate.

## Alternatives considered

- **A trait with an implementation per database.** Every query written twice, once per implementation. With one set of queries and a small `Db` under it, a fix reaches both.
- **sqlx**, whose `Any` driver speaks both. A large dependency, and its query macros are what the maintainer's projects avoid.
- **A pool of Postgres connections.** One connection per process keeps a send one serial transaction there too; throughput comes from more processes. A pool can follow if one process needs it.

## Security considerations

- **Namespaces** are kept apart by every query naming one, on both databases, and tested on both.
- **The database URL** holds a password. It is read from the command line or the environment and never logged.

## Open questions

- **TLS to Postgres.** Managed Postgres requires it; `tokio-postgres` needs a TLS crate for it. Not needed for a database on the same machine or network.

## Implementation status

Built in [M5](../milestones/m5-postgres-and-namespaces.md) on 2026-10-09. Found while building: Postgres cannot infer a parameter's type from `?4 IS NULL` alone, so optional parameters are written `CAST(?4 AS TEXT) IS NULL`, which SQLite accepts too. The whole test suite runs on both databases. Posting a wake twice from two processes is prevented by the lease but not tested; it would be harmless, since wakes are at-least-once.
