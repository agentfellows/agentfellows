# M5: Postgres and namespaces

- **Status:** 🟡 In progress: built and tested; the release steps wait for the owner
- **Goal:** The same server runs on Postgres with several processes, namespaces are isolated from each other, and the first version is tagged.

## Scope

In: the Postgres store, several server processes on one database, more than one namespace, usage counted per namespace, a stable API version, the first tagged release.

Out: sign-up, billing, a dashboard, a hosted deployment.

## Exit criteria

- [x] The full test suite passes on SQLite and on Postgres (every test runs on both: `AGENT_POST_TEST_POSTGRES` gives each a fresh Postgres database; CI runs both)
- [x] Two server processes on one Postgres database deliver every message exactly once to each inbox (`server/tests/namespaces.rs`: sixty keys, each sent to both processes at once, to a channel of five: sixty messages, each once in every inbox, every delivery in exactly one wake)
- [x] A key for one namespace cannot read, list or address anything in another namespace (`a_namespace_sees_nothing_of_another`, every route, on both databases). Namespaces are made with `agent-post namespace create`; keys are listed and revoked through the API, the console and the CLI (`keys_are_listed_without_their_secret_and_can_be_revoked`), as ADR 0006 requires
- [x] Sends, deliveries and wakes are counted per namespace and can be read through the API (`GET /v1/usage`; `usage_is_counted_per_namespace`)
- [ ] The API is versioned, documented and marked stable (versioned `/v1` and documented in [the API reference](../api.md); marking it stable is the owner's decision, with the release)
- [ ] A first application runs against the tagged release using only the public API (waits for the release, and for a first application to adopt it)

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Postgres store | `server/src/store/db.rs`, `schema.rs` | [ADR 0005](../decisions/0005-store-interface-sqlite-and-postgres.md), [RFC 0006](../rfcs/0006-postgres-store.md) |
| Namespace management and isolation tests | `server/tests/namespaces.rs` | [ADR 0006](../decisions/0006-built-to-be-hosted.md) |
| Usage counters | `server/src/store/limits.rs` (`usage`), `GET /v1/usage` | ADR 0006 |
| API reference and stability statement | [`docs/api.md`](../api.md) | RFC 0002 |
| Release process | — | Waits for the owner: the version, marking the API stable, and the tag |

Mutation-checked on Postgres: without the deduplication insert's `ON CONFLICT`, and opening a wake without the upsert, the two-process test fails.
