# ADR 0005: Row-level security binds the application's role, not the owner

- **Status:** Accepted
- **Date:** 2026-10-20
- **Supersedes:** the last sentence of ADR 0003's Postgres decision, "The policies are forced, so they apply to the tables' owner too."

## Context

ADR 0003 forced row-level security on agent-lore's tables, so the policies applied to the role that owns them as well as to the application's role. The aim was a second lock even for an application that connects as the owner.

Backups are made by the owner. `pg_dump` turns row-level security off for its session and refuses to dump a table whose policies would still apply to it, so with the policies forced, `pg_dump` run as the owner failed on the first agent-lore table: "query would be affected by row-level security policy for table". Only a superuser, who bypasses every policy, could back the database up. Many applications run on a managed Postgres where they are not superuser, and an application that installs agent-lore must not lose its backups by doing so.

## Decision

We will enable row-level security on agent-lore's tables without forcing it. Schema version 3 removes the forcing from databases at version 1 or 2.

The application's role, which [`grant_sql`] is given to, is not the owner, so the policies bind it exactly as before: a query that forgot to name its scopes still sees only the scopes its transaction was given. The owner reads every row, as an owner of any table does.

## Consequences

- `pg_dump` as the owning role backs up agent-lore's tables with the rest of the application's database.
- An application that connects as the owner for everyday work has only the first lock, its queries naming their scopes. The README and `grant_sql` already say to run as a separate role; this ADR makes that the only way to have both locks.
- A test proves the owner reads every row with row-level security off, as `pg_dump` does, and that the application's role still sees nothing unscoped.

[`grant_sql`]: ../../src/postgres/schema.rs
