# M5: Postgres and namespaces

- **Status:** ⚪ Planned
- **Goal:** The same server runs on Postgres with several processes, namespaces are isolated from each other, and the first version is tagged.

## Scope

In: the Postgres store, several server processes on one database, more than one namespace, usage counted per namespace, a stable API version, the first tagged release.

Out: sign-up, billing, a dashboard, a hosted deployment.

## Exit criteria

- [ ] The full test suite passes on SQLite and on Postgres
- [ ] Two server processes on one Postgres database deliver every message exactly once to each inbox
- [ ] A key for one namespace cannot read, list or address anything in another namespace
- [ ] Sends, deliveries and wakes are counted per namespace and can be read through the API
- [ ] The API is versioned, documented and marked stable
- [ ] A first application runs against the tagged release using only the public API

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Postgres store | `internal/store` | [ADR 0005](../decisions/0005-store-interface-sqlite-and-postgres.md) |
| Namespace management and isolation tests | `internal/api`, `internal/store` | [ADR 0006](../decisions/0006-built-to-be-hosted.md) |
| Usage counters | `internal/core` | ADR 0006 |
| API reference and stability statement | `docs/` | RFC 0002 |
| Release process | — | — |
