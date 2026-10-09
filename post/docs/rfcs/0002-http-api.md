# RFC 0002: HTTP API

- **Status:** Implemented (M1 to M4)
- **Created:** 2026-10-09
- **Component:** the `agent-post` server (`server/src/api.rs`), the Rust SDK (`sdk/rust`)
- **Related:** [RFC 0001](0001-message-model-and-guarantees.md), [ADR 0003](../decisions/0003-server-with-an-api-first.md), [ADR 0005](../decisions/0005-store-interface-sqlite-and-postgres.md), [ADR 0006](../decisions/0006-built-to-be-hosted.md), [ADR 0007](../decisions/0007-rust-as-implementation-language.md)

## Summary

Version 1 of agent-post's HTTP API, the only way into the server: its resources, how a caller authenticates, what a message and a delivery look like on the wire, the errors, and how the API is versioned. This RFC covers what M1 builds (addresses, send, read, acknowledge) and fixes the shapes later milestones extend (channels, threads, limits, hooks).

## Motivation

The SDK, the CLI, the MCP server and every application talk to agent-post through this API (ADR 0003). If its shapes are settled late, every client changes with them. Writing them down before the first line of server code keeps M1 small and lets later milestones add fields without breaking anyone.

## Design

### Basics

- **Base path:** `/v1`. A breaking change gets `/v2`; fields are only ever added within a version.
- **Format:** JSON in and out, UTF-8. Unknown fields in a request are refused (`invalid`), so a typo is not silently ignored.
- **Times:** RFC 3339 in UTC with milliseconds, such as `2026-10-09T10:15:00.123Z`.
- **Identifiers:** messages `msg_` and threads `th_`, each followed by a time-ordered UUID (v7) in lowercase hex. A thread may also be an identifier the application chooses.
- **Authentication:** `Authorization: Bearer <key>`. A key belongs to one namespace, and every request is scoped to that namespace: nothing in another namespace can be read, listed or addressed. Keys are stored as SHA-256 hashes and shown once, when made. Keys scoped to one address (for agents connecting directly) come in M4.
- **Health:** `GET /v1/health` needs no key and answers `{"ok": true}`.

### Addresses

An address is an identifier the application chooses: 1 to 128 characters from `A-Z a-z 0-9 . _ : -`. It must exist before mail can be sent to or from it, so a typo is refused instead of filling an inbox nobody reads.

| Call | Does |
|---|---|
| `PUT /v1/addresses/{address}` | Creates the address, or does nothing if it exists. `201` when created, `200` when it existed. |
| `GET /v1/addresses` | Lists the namespace's addresses, with the number of unread and unacknowledged deliveries for each. |

### Channels

A channel is a named list of member addresses (RFC 0001). Channels and addresses share one set of names in a namespace, so a recipient is never ambiguous: creating either with a name the other has is refused with `name_taken`.

| Call | Does |
|---|---|
| `PUT /v1/channels/{name}` | Creates the channel, or does nothing if it exists. `201` or `200` |
| `GET /v1/channels`, `GET /v1/channels/{name}` | The channels, or one, each with its members |
| `PUT /v1/channels/{name}/members/{address}` | Adds a member. It receives what is sent from now on, not what was sent before |
| `DELETE /v1/channels/{name}/members/{address}` | Removes a member. What it already received stays in its inbox |

A message sent to a channel is one message, with `"to_channel": true`, and one delivery for each member at the moment of sending, except the sender: an agent posting to its own team does not mail itself. All of the deliveries are written in the transaction that stores the message. A channel cannot send.

### Threads

`GET /v1/threads/{thread}` returns a thread's messages in the order they were accepted, with `limit` (default 50, at most 500). An inbox is also returned in the order its mail was accepted, so a recipient reads each thread in order (RFC 0001, guarantee 3).

### Sending

`POST /v1/messages`

```json
{
  "dedup_key": "planner-1:release-notes:0.5",
  "sender": "planner-1",
  "recipient": "writer-2",
  "kind": "request",
  "body": "Draft the release notes for version 0.5.",
  "thread": "th_0199c1f2...",
  "in_reply_to": "msg_0199c1e0...",
  "labels": { "origin": "internal" }
}
```

| Field | Required | Meaning |
|---|---|---|
| `dedup_key` | yes | 1 to 200 characters. A second send with the same key in the namespace returns the first message and stores nothing |
| `sender`, `recipient` | yes | The sender is an address in the namespace; the recipient is an address or a channel |
| `kind` | yes | A short word the application chooses, 1 to 64 characters. Not interpreted |
| `body` | yes | Text, at most 64 KiB. Larger content is passed by reference, for example in a label |
| `thread` | no | Groups a conversation. A reply without one joins the thread of the message it answers; any other message without one starts a new thread |
| `in_reply_to` | no | The message this answers, in the same namespace. The reply's hop count is the original's plus one |
| `labels` | no | A JSON object, at most 4 KiB, stored and returned unchanged. Not interpreted |

The answer is `201` with the message, or `200` with the first message if the key was already used. Either way the body says which:

```json
{
  "message": {
    "id": "msg_0199c1f3...",
    "sender": "planner-1",
    "recipient": "writer-2",
    "thread": "th_0199c1f2...",
    "kind": "request",
    "body": "Draft the release notes for version 0.5.",
    "in_reply_to": "msg_0199c1e0...",
    "labels": { "origin": "internal" },
    "hops": 1,
    "accepted_at": "2026-10-09T10:15:00.123Z",
    "to_channel": false
  },
  "duplicate": false
}
```

When the answer is a success, the message and its delivery are on disk (RFC 0001, guarantee 1).

`GET /v1/messages/{id}` returns the message and its deliveries, each with its state.

### Reading and acknowledging

A delivery is one message in one inbox, with its own state: `delivered`, then `read` when fetched, then `acknowledged` when the recipient has dealt with it.

| Call | Does |
|---|---|
| `POST /v1/addresses/{address}/inbox/fetch` | Returns the address's `delivered` mail, oldest first, and marks it `read`. Body `{"limit": n}`, default 50, at most 500. A run calls this at its start |
| `GET /v1/addresses/{address}/inbox` | Lists the inbox without changing anything. Query `state` (`delivered`, `read`, `acknowledged`; default all three) and `limit`. For inspecting, not for a run |
| `POST /v1/addresses/{address}/inbox/ack` | Body `{"ids": ["msg_..."]}`. Marks those deliveries `acknowledged`, whether `delivered` or `read`. Answers `{"acknowledged": n}`: ids already acknowledged or not in this inbox are skipped, so a repeat is harmless |

Fetching changes state, so it is a `POST`; listing does not, so it is a `GET`. A delivery as returned:

```json
{
  "message": { "id": "msg_...", "sender": "planner-1", "...": "..." },
  "state": "read",
  "delivered_at": "2026-10-09T10:15:00.123Z",
  "read_at": "2026-10-09T10:15:02.004Z",
  "acknowledged_at": null
}
```

### Errors

Every error has the same body, with a code a program can act on and a message for a person:

```json
{ "error": { "code": "unknown_recipient", "message": "no address \"writer-9\" in this namespace" } }
```

| Status | Code | When |
|---|---|---|
| 400 | `invalid` | A field is missing, malformed, too long, or unknown |
| 401 | `unauthorized` | No key, or a key that is not valid |
| 404 | `not_found` | No such message, address, channel or thread in this namespace |
| 403 | `not_a_member` | The sender, or a tagged address, is not a member of the room (RFC 0008) |
| 409 | `name_taken` | An address or a channel already has the name |
| 422 | `unknown_recipient` | The recipient is not an address or a channel in the namespace |
| 422 | `unknown_sender` | The sender is not an address in the namespace |
| 422 | `unknown_reply` | `in_reply_to` names no message in the namespace |
| 422 | `hop_limit_exceeded` | The message would be over the namespace's hop limit (RFC 0003) |
| 403 | `forbidden` | A key for one address asked for something outside it (RFC 0004) |
| 422 | `refused_by_hook` | The application's hook refused the delivery; its reason is the message (RFC 0004) |
| 503 | `hook_unavailable` | The hook did not answer properly (RFC 0004) |
| 429 | `rate_limited` | Over a rate limit (RFC 0003). `retry_after` in the body, in seconds, and the `Retry-After` header |
| 500 | `internal` | Anything else. The details are in the server's log, never in the answer |

### Limits and wakes

`GET` and `PUT /v1/limits` read and change the namespace's limits; `GET /v1/wakes?after=ID` lists wakes emitted after the wake `ID`, oldest first. Both are defined in [RFC 0003](0003-limits.md).

### Hooks, keys, wakes and MCP

`GET`/`PUT /v1/hooks`, `POST /v1/hooks/secret`, `POST /v1/keys` and `GET /v1/wakes/stream` are defined in [RFC 0004](0004-hooks-and-wakes.md); `POST /v1/mcp` in [RFC 0005](0005-mcp-server.md); `GET /v1/usage` (messages, deliveries and wakes, in all or `since` a time) in M5. Every route is listed in [the API reference](../api.md).

### Running the server

One binary, `agent-post`, with one SQLite file, or a Postgres database for several processes (RFC 0006): `--db` (or `AGENT_POST_DB`) takes a file path or a `postgres://` URL.

| Command | Does |
|---|---|
| `agent-post init [--db FILE]` | Creates the database and the `default` namespace, and prints a new key |
| `agent-post key create [--db FILE] [--namespace NS] [--name NAME] [--address A]` | Prints another key, for the namespace or for one address in it |
| `agent-post key list`, `key revoke ID` | Lists a namespace's keys (never the keys themselves), or revokes one |
| `agent-post namespace create NAME`, `namespace list` | Makes another namespace, printing its first key, or lists them |
| `agent-post serve [--db FILE] [--addr HOST:PORT]` | Serves the API. Default `127.0.0.1:7340`, database `agent-post.db` |

The same binary is also the command-line client, through the SDK, with `AGENT_POST_URL` and `AGENT_POST_KEY`: `agent-post address add`, `send`, `inbox`, `fetch`, `ack`.

SQLite runs in WAL mode with `synchronous = FULL`, so a send that has returned survives a crash of the machine, not only of the process.

## Alternatives considered

- **Sending without registering addresses.** Simpler, but a misspelt recipient would fill an inbox nobody reads. RFC 0001 already lists `unknown_recipient`.
- **Fetching with a `GET` that marks mail read.** Proxies and browsers may repeat a `GET`. A `POST` says that it changes state.
- **The deduplication key as an `Idempotency-Key` header.** It is part of the message's identity, kept with it, so it belongs in the body. Making it required means every client thinks about retries from the start.
- **gRPC.** Harder to call from a shell, a browser or an agent's tool. JSON over HTTP is what every language and agent can already use.

## Security considerations

- **A namespace key can send as any address in its namespace** (RFC 0001). Keys for one address come in M4.
- **Crossing namespaces.** Every query carries the key's namespace. Tested from M1 with a second namespace made directly in the store, and as a security property in M5.
- **Keys at rest** are SHA-256 hashes; a stolen database does not give working keys. A key is compared by its hash, through an indexed lookup.
- **Error messages** never echo a key, and an internal error's details go only to the log.
- **Bodies and labels are opaque**: never interpreted, never rendered as HTML by the server.

## Open questions

- **Pagination** beyond `limit`: a cursor (`after: msg_...`) when inboxes grow large. Not needed for M1.
- **Expiry and retention** (RFC 0001): the `expired` state and how long acknowledged mail is kept.

## Implementation status

Built in [M1](../milestones/m1-core.md) on 2026-10-09: basics, addresses, sending, reading, acknowledging, errors, the binary and its client commands, and the Rust SDK (`sdk/rust`). Channels and threads added in [M2](../milestones/m2-channels-and-threads.md) the same day, with `name_taken`. Limits, hooks and wakes extend it in later milestones.
