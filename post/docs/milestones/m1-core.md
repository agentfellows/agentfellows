# M1: Core

- **Status:** ✅ Done (2026-10-09)
- **Goal:** One agent can send another a message through the HTTP API, and the message survives a restart.

## Scope

In: namespaces (one default), addresses, inboxes, send with a deduplication key, read, acknowledge, delivery states, the SQLite store behind the store interface, namespace API keys, the Rust SDK for these calls, a CLI to send and read.

Out: channels, thread ordering, limits, hooks, wakes over the network, MCP, Postgres.

## Exit criteria

- [x] A message sent through the API appears in the recipient's inbox and moves through delivered, read and acknowledged (`server/tests/api.rs`: `a_message_moves_through_delivered_read_and_acknowledged`)
- [x] A test kills the server after a send has returned success, restarts it, and the message is in the inbox (`server/tests/process.rs`: `a_send_that_returned_survives_a_kill`)
- [x] Two sends with the same deduplication key create one message (`the_same_deduplication_key_makes_one_message`)
- [x] A send to an unknown address is refused with a reason code (`unknown_addresses_and_replies_are_refused_with_a_code`: `unknown_recipient`, `unknown_sender`, `unknown_reply`)
- [x] A request without a valid namespace key is refused (`a_request_without_a_valid_key_is_refused`; and `namespaces_do_not_see_each_other`)
- [x] The server runs as one binary with one SQLite file (`agent-post serve`; the kill test checks nothing but the database, with SQLite's own `-wal` and `-shm` beside it, is written)

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Records and delivery states | `server/src/model.rs` | [RFC 0001](../rfcs/0001-message-model-and-guarantees.md) |
| Store, SQLite | `server/src/store.rs` | [ADR 0005](../decisions/0005-store-interface-sqlite-and-postgres.md) |
| HTTP API: send, read inbox, acknowledge | `server/src/api.rs` | [RFC 0002](../rfcs/0002-http-api.md) |
| Namespace keys | `server/src/store.rs`, `server/src/api.rs` | [ADR 0006](../decisions/0006-built-to-be-hosted.md) |
| Rust SDK | `sdk/rust` (`agent-post-client`) | [RFC 0002](../rfcs/0002-http-api.md) |
| CLI | `server/src/main.rs`: the same `agent-post` binary | [RFC 0002](../rfcs/0002-http-api.md) |

Explained, with diagrams, in [how it works](../how-it-works.md). Mutation-checked: without the deduplication lookup, with a message lookup that ignores the namespace, and without authentication, a test fails each time. The store interface is one type, `Store`, with SQLite inside; the Postgres implementation comes behind it in M5.
