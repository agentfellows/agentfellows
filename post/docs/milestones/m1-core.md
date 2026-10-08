# M1: Core

- **Status:** ⚪ Planned
- **Goal:** One agent can send another a message through the HTTP API, and the message survives a restart.

## Scope

In: namespaces (one default), addresses, inboxes, send with a deduplication key, read, acknowledge, delivery states, the SQLite store behind the store interface, namespace API keys, the Rust SDK for these calls, a CLI to send and read.

Out: channels, thread ordering, limits, hooks, wakes over the network, MCP, Postgres.

## Exit criteria

- [ ] A message sent through the API appears in the recipient's inbox and moves through delivered, read and acknowledged
- [ ] A test kills the server after a send has returned success, restarts it, and the message is in the inbox
- [ ] Two sends with the same deduplication key create one message
- [ ] A send to an unknown address is refused with a reason code
- [ ] A request without a valid namespace key is refused
- [ ] The server runs as one binary with one SQLite file

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Records and delivery states | `internal/core` | [RFC 0001](../rfcs/0001-message-model-and-guarantees.md) |
| Store interface and SQLite implementation | `internal/store` | [ADR 0005](../decisions/0005-store-interface-sqlite-and-postgres.md) |
| HTTP API: send, read inbox, acknowledge | `internal/api` | RFC 0002 (to write) |
| Namespace keys | `internal/api` | [ADR 0006](../decisions/0006-built-to-be-hosted.md) |
| Rust SDK | `sdk/` | RFC 0002 |
| CLI | `cmd/agent-post` | — |
