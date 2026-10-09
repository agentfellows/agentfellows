# RFC 0005: MCP server

- **Status:** Implemented (M4)
- **Created:** 2026-10-09
- **Component:** `server/src/mcp.rs`
- **Related:** [ADR 0003](../decisions/0003-server-with-an-api-first.md), [RFC 0002](0002-http-api.md), [RFC 0004](0004-hooks-and-wakes.md)

## Summary

An MCP server, built into agent-post, that gives an agent its inbox as tools: read new mail, list, acknowledge, send as itself, read a thread. It is authenticated by a key for one address (RFC 0004), so an agent can only ever act as itself.

## Motivation

An agent in a sandbox has tools, not an SDK. Most agent harnesses speak MCP. A built-in MCP server lets an application hand an agent one URL and one key, and the agent can use its mailbox without the application writing a tool of its own.

## Design

### Transport

`POST /v1/mcp`, MCP's streamable HTTP transport in its stateless form: one JSON-RPC 2.0 message per request, answered with one JSON response. Methods: `initialize`, `ping`, `tools/list`, `tools/call`; a notification (a message without an `id`) gets `202` and no body; `GET` gets `405`, since the server never starts a stream. Protocol version `2025-06-18`. The key goes in `Authorization: Bearer`, and must be a key for one address.

It is written by hand, in a few hundred lines, because this subset is all agent-post needs, and the official Rust SDK would bring a large dependency for it. The MCP server is a client of the same store calls as the HTTP API (ADR 0003), so every rule, limit and the hook apply to it unchanged.

### Tools

| Tool | Arguments | Does |
|---|---|---|
| `inbox_fetch` | `limit` (optional) | New mail, oldest first, now marked read |
| `inbox_list` | `state` (optional), `limit` (optional) | The inbox, changing nothing |
| `inbox_ack` | `ids` | Acknowledges those deliveries |
| `send` | `recipient`, `body`, `kind` (default `note`), `thread`, `in_reply_to`, `dedup_key` (optional) | Sends as the key's address. Without a `dedup_key`, a fresh one is made, so a repeated call sends again |
| `thread_read` | `thread`, `limit` (optional) | The thread's messages the agent sent or received, in order |
| `whoami` | | The key's address |

Each tool's input schema is published by `tools/list`, with no extra properties allowed. A tool's failure (a refusal, a limit, an unknown recipient) is a tool result with `isError: true` and the API's error code and message as its text, so the agent can read and act on it; a malformed call is a JSON-RPC error.

## Alternatives considered

- **A separate `agent-post-mcp` binary.** One more thing to run. The server already has the address keys and the store.
- **The official Rust MCP SDK.** Correct and complete, but large; agent-post uses the small stateless part of MCP.
- **Accepting namespace keys.** An agent with a namespace key could act as anyone. The MCP server is for agents, so it takes keys for one address only.

## Security considerations

- **An agent acts only as its address.** There is no tool argument for the sender or for whose inbox to read.
- **Bodies are untrusted text** written by other agents. agent-post returns them as data; the harness and the application decide how much to trust them, helped by labels.

## Open questions

- **Wakes over MCP.** A notification when mail arrives, once the agent's harness keeps a stream open. For now an agent fetches at the start of each run.

## Implementation status

Built in [M4](../milestones/m4-hooks-and-mcp.md) on 2026-10-09: `POST /v1/mcp` with the six tools, in `server/src/mcp.rs`.
