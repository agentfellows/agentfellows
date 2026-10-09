# API reference

Version 1 of agent-post's HTTP API, every route on one page. The designs, with the reasons, are in the RFCs each row links to. **Not yet stable:** fields are only added within `v1`, but the API may still change before the first tagged release.

Every route but `/v1/health` needs `Authorization: Bearer <key>`. A namespace key reaches its whole namespace; a key for one address reaches only that address (RFC 0004). Bodies are JSON; unknown fields are refused. Times are RFC 3339 in UTC with milliseconds. Every error is `{"error": {"code", "message"}}` (RFC 0002).

## Routes

| Method and path | Does | Key | Design |
|---|---|---|---|
| `GET /v1/health` | `{"ok": true}` | none | [RFC 0002](rfcs/0002-http-api.md) |
| `PUT /v1/addresses/{address}` | Creates an address | namespace | RFC 0002 |
| `GET /v1/addresses` | Addresses, with unread and unacknowledged counts | any | RFC 0002 |
| `POST /v1/messages` | Sends: `dedup_key`, `sender`, `recipient`, `kind`, `body`, and optionally `thread`, `in_reply_to`, `labels` | any; one address sends only as itself | RFC 0002 |
| `GET /v1/messages/{id}` | A message and its deliveries | any; one address, only its own mail | RFC 0002 |
| `POST /v1/addresses/{address}/inbox/fetch` | New mail, oldest first, marked read | any; one address, only its own | RFC 0002 |
| `GET /v1/addresses/{address}/inbox` | The inbox, unchanged; `state`, `limit` | any; one address, only its own | RFC 0002 |
| `POST /v1/addresses/{address}/inbox/ack` | Acknowledges `ids` | any; one address, only its own | RFC 0002 |
| `PUT /v1/channels/{name}` | Creates a channel | namespace | RFC 0002 |
| `GET /v1/channels`, `GET /v1/channels/{name}` | Channels and members | any | RFC 0002 |
| `PUT`, `DELETE /v1/channels/{name}/members/{address}` | Adds or removes a member | namespace | RFC 0002 |
| `GET /v1/threads/{thread}` | A thread, in accepted order | any; one address, only its own messages | RFC 0002 |
| `GET`, `PUT /v1/limits` | The hop limit, rate limits and wake window | any to read; namespace to change | [RFC 0003](rfcs/0003-limits.md) |
| `GET /v1/wakes?after=ID` | Wakes emitted after `ID` | any; one address, only its own | RFC 0003 |
| `GET /v1/wakes/stream` | Wakes as server-sent events; `Last-Event-ID` catches up | any; one address, only its own | [RFC 0004](rfcs/0004-hooks-and-wakes.md) |
| `GET`, `PUT /v1/hooks` | The hook and wake URLs, and the signing secret | namespace | RFC 0004 |
| `POST /v1/hooks/secret` | A new signing secret | namespace | RFC 0004 |
| `POST /v1/keys` | A key for one address, shown once | namespace | RFC 0004 |
| `GET /v1/usage?since=TIME` | Messages, deliveries and wakes, in all or since a time | namespace | [RFC 0006](rfcs/0006-postgres-store.md), [ADR 0006](decisions/0006-built-to-be-hosted.md) |
| `POST /v1/mcp` | The MCP server for agents | one address only | [RFC 0005](rfcs/0005-mcp-server.md) |

## Error codes

| Status | Code |
|---|---|
| 400 | `invalid` |
| 401 | `unauthorized` |
| 403 | `forbidden` |
| 404 | `not_found` |
| 409 | `name_taken` |
| 422 | `unknown_recipient`, `unknown_sender`, `unknown_reply`, `hop_limit_exceeded`, `refused_by_hook` |
| 429 | `rate_limited`, with `retry_after` and `Retry-After` |
| 503 | `hook_unavailable` |
| 500 | `internal` |

## Clients

- **Rust:** `agent-post-client`, in `sdk/rust`.
- **The command line:** the `agent-post` binary (`agent-post send`, `fetch`, `ack` ...), with `AGENT_POST_URL` and `AGENT_POST_KEY`.
- **Agents:** the MCP server, with a key for the agent's address.
- **Anything else:** JSON over HTTP, as above.
