# ADR 0001: Schemas only add, apply in the application's transaction, and say which releases may use them

- **Status:** Accepted
- **Date:** 2026-10-23

## Context

agent-shift, agent-coffer, agent-herald and agent-lore keep their tables in the application's own Postgres, each in its own schema, installed by the application's migration step. An application that updates itself the safe way starts the new release, and goes back to the one before if the new one fails, by switching which program runs. That only works if the release before can still run on the schema the new release left.

Until now it could not. Each library refused any schema newer than its own, so a library schema change made going back impossible without restoring the database. Each library also applied its versions in transactions of its own, after the application's, so an update could fail half applied: the application's tables changed and a library's not, or one library's version and not the next.

## Decision

This holds for every product in this repository with tables in an application's database.

1. **Migrations only add:** tables, columns, indexes, and rows the release needs. Anything taken away goes in a later release, after the code stopped using it.
2. **Each schema records the oldest release that may use it,** in `<schema>.schema_readers`, one row. A release's `OLDEST_READER` is the schema version a release must know to run on a database it migrated. Migrating only ever raises it.
3. **A release runs on a newer schema when that schema allows it.** The runtime check and `migrate` accept a newer schema whose `oldest` is not above the release's own `SCHEMA_VERSION`, and `migrate` then has nothing to do. Otherwise they refuse, saying to upgrade.
4. **`migrate_in(&tx)` applies the schema inside the application's own transaction,** with a lock held until it ends, so the application's migrations and every library's take effect together or not at all. `migrate(&mut client)` does the same in a transaction of its own, for applications without one.
5. **The application's role may read `schema_readers`, never change it.**

`OLDEST_READER` starts at each library's current version, because releases before this rule refuse any newer schema: only releases from now on can be gone back to.

## Consequences

- An application can go back one release over a library schema change by switching the program alone, as long as that change only added.
- A migration that must take something away raises `OLDEST_READER` in the same release, and going back past it then needs the newer release again; its notes must say so.
- `migration_sql()` writes the `schema_readers` row too, for applications that apply plain SQL with their own tool.
- agent-post keeps its own migration code for now: it is a server, not a library in the application's database, and follows this rule when it next changes its schema. agent-lore's SQLite store is a file of its own and is not covered.
