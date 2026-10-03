# M4: Hooks and MCP

- **Status:** ⚪ Planned
- **Goal:** An application can enforce its own rules on every delivery, be told when an agent has mail, and let an agent read its inbox directly.

## Scope

In: the pre-delivery hook, labels on the envelope, wakes delivered by signed webhook and by a long-lived connection, per-address keys, an MCP server exposing inbox tools to an agent.

Out: Postgres, a hosted service.

## Exit criteria

- [ ] An application that registers a hook can refuse a delivery, and the sender receives `refused_by_hook` with the application's reason
- [ ] With the hook unreachable, sends are refused with `hook_unavailable`
- [ ] Labels set on send are returned unchanged on read
- [ ] A wake webhook is signed, and a receiver can verify the signature
- [ ] An agent using the MCP server with a per-address key can read and acknowledge its own inbox, send as itself, and cannot read another address's inbox

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Pre-delivery hook | `internal/hooks` | [ADR 0004](../decisions/0004-governance-through-hooks.md), RFC 0004 (to write) |
| Labels | `internal/core` | [RFC 0001](../rfcs/0001-message-model-and-guarantees.md) |
| Wake delivery | `internal/wakes` | RFC 0004 |
| Per-address keys | `internal/api` | [ADR 0006](../decisions/0006-built-to-be-hosted.md) |
| MCP server | `cmd/agent-post`, `internal/mcp` | RFC 0005 (to write) |
