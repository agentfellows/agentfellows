# M4: Hooks and MCP

- **Status:** ✅ Done (2026-10-09)
- **Goal:** An application can enforce its own rules on every delivery, be told when an agent has mail, and let an agent read its inbox directly.

## Scope

In: the pre-delivery hook, labels on the envelope, wakes delivered by signed webhook and by a long-lived connection, per-address keys, an MCP server exposing inbox tools to an agent.

Out: Postgres, a hosted service.

## Exit criteria

- [x] An application that registers a hook can refuse a delivery, and the sender receives `refused_by_hook` with the application's reason (`server/tests/hooks.rs`: `the_hook_decides_each_delivery_and_its_calls_are_signed`)
- [x] With the hook unreachable, sends are refused with `hook_unavailable` (`an_unreachable_or_broken_hook_refuses_the_send`, and for a hook that answers 500)
- [x] Labels set on send are returned unchanged on read (`labels_come_back_unchanged`, nested values and nulls included, through the hook)
- [x] A wake webhook is signed, and a receiver can verify the signature (`wakes_are_posted_signed_and_tried_again`: verified with `agent_post::hooks::verify`; refused once, then taken once)
- [x] An agent using the MCP server with a per-address key can read and acknowledge its own inbox, send as itself, and cannot read another address's inbox (`server/tests/agents.rs`: `an_agent_reads_acknowledges_and_sends_through_mcp`, `a_key_for_one_address_reaches_only_that_address`, `the_mcp_transport_answers_as_json_rpc`)

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Pre-delivery hook | `server/src/hooks.rs`, `server/src/api.rs` (`send_as`) | [ADR 0004](../decisions/0004-governance-through-hooks.md), [RFC 0004](../rfcs/0004-hooks-and-wakes.md) |
| Labels | `server/src/model.rs` | [RFC 0001](../rfcs/0001-message-model-and-guarantees.md) |
| Wake delivery | `server/src/server.rs`, `server/src/store/hooks.rs`, the stream in `server/src/api.rs` | [RFC 0004](../rfcs/0004-hooks-and-wakes.md) |
| Per-address keys | `server/src/store/mod.rs`, `server/src/api.rs` | [ADR 0006](../decisions/0006-built-to-be-hosted.md), [RFC 0004](../rfcs/0004-hooks-and-wakes.md) |
| MCP server | `server/src/mcp.rs` | [RFC 0005](../rfcs/0005-mcp-server.md) |

Mutation-checked: sending as any address, never asking the hook, an unreachable hook allowing, threads shown unfiltered to a key for one address, a failed wake post counted as sent, and signing with another secret each fail a test.
