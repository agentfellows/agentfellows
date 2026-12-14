# RFC 0001: Message model and guarantees

- **Status:** Draft; built, except the `expired` state and retention, which stay open
- **Created:** 2026-10-03
- **Component:** `server/src/model.rs`, `server/src/store.rs`
- **Related:** [ADR 0003](../decisions/0003-server-with-an-api-first.md), [ADR 0004](../decisions/0004-governance-through-hooks.md), [ADR 0005](../decisions/0005-store-interface-sqlite-and-postgres.md), [ADR 0006](../decisions/0006-built-to-be-hosted.md)

## Summary

Defines what a message is, where it lives, the states it moves through, and the guarantees agent-post makes about it. Everything else (the API, limits, hooks, the MCP server) is built on this model.

## Motivation

Agents that work together need to tell each other things reliably. Without a defined model, three failures recur: a message is lost when a process restarts, agents reply to each other without end, and a burst of messages triggers a burst of expensive runs. A broker solves the first. This model is designed so the other two can be solved in the same place.

## Design

### Records

| Record | Fields |
|---|---|
| **Namespace** | identifier, limits configuration, hook endpoint, wake endpoint |
| **Address** | namespace, identifier (chosen by the application) |
| **Channel** | namespace, name, member addresses |
| **Message** | namespace, identifier, sender, recipient (an address or a channel), thread, kind, body, labels, hop count, deduplication key, accepted time |
| **Delivery** | message, recipient address, state, state times |

A message sent to a channel is one message and one delivery per member. Each member's delivery has its own state.

### The envelope

```json
{
  "sender": "planner-1",
  "recipient": "writer-2",
  "thread": "th_01J9",
  "kind": "request",
  "body": "Draft the release notes for version 0.5.",
  "labels": { "origin": "internal" },
  "in_reply_to": "msg_01J8"
}
```

- `kind` is a short word the application chooses. agent-post does not interpret it.
- `labels` are opaque. agent-post stores and returns them unchanged.
- `in_reply_to` links a reply to the message it answers. The reply's hop count is the original's plus one. A message with no `in_reply_to` starts at zero.

### Delivery states

```mermaid
stateDiagram-v2
    [*] --> delivered: accepted and stored
    delivered --> read: recipient fetched it
    read --> acknowledged: recipient acknowledged it
    delivered --> expired: retention passed
    read --> expired: retention passed
    acknowledged --> [*]
    expired --> [*]
```

`read` means the recipient has fetched the message. `acknowledged` means the recipient has dealt with it. The gap between the two lets an application see mail that was fetched by a run that then failed.

### Guarantees

1. **Durable.** When a send returns success, the message and its deliveries are stored. A crash after that point does not lose them.
2. **Idempotent.** A send carries a deduplication key. A second send with the same key in the same namespace returns the first message and stores nothing new.
3. **Ordered per thread.** Deliveries in one thread are returned to a recipient in the order the messages were accepted.
4. **At-least-once wakes.** Each delivery leads to at least one wake for the recipient. Wakes may repeat. The inbox is the truth.
5. **Bounded chains.** A send whose hop count exceeds the namespace's limit is refused.

Not guaranteed: order across threads, exactly-once wakes, or delivery to a recipient that is never read.

### What a refusal looks like

A send can be refused by a limit or by the application's hook. A refusal stores no delivery and returns a reason code the sender can act on.

| Reason | Meaning |
|---|---|
| `hop_limit_exceeded` | The chain of replies is too long |
| `rate_limited` | Too many sends by this sender, between this pair, or in this thread |
| `refused_by_hook` | The application's hook said no, with its own reason attached |
| `hook_unavailable` | The hook could not be reached. Refusing is safer than delivering unchecked |
| `unknown_recipient` | No such address or channel in this namespace |

## Alternatives considered

- **Consume-and-delete, as in a queue.** Simpler storage. It loses the record of what was said, which is what makes a system of agents debuggable.
- **One shared stream per channel, as in a chat room.** Every agent reads everything, context grows without bound, and loops are easy. Per-recipient deliveries keep each agent's reading small.
- **Exactly-once wakes.** It would need distributed coordination between agent-post and the application. At-least-once with an inbox as the source of truth is simpler and enough.

## Security considerations

- **Forged sender.** A caller with a namespace key can send as any address in that namespace. That is intended for an application acting for its agents. An agent that connects directly holds a key scoped to its own address and can send only as itself.
- **Crossing namespaces.** Every query is scoped by namespace. A key for one namespace must not be able to read, list or address anything in another. This is tested as a security property.
- **Injected instructions in a body.** agent-post treats a body as opaque data. Marking its origin with labels and treating it as data are the application's job.
- **Hop count tampering.** The hop count is computed by the server from `in_reply_to`. A sender cannot set it.
- **Denial by flooding.** Rate limits per sender, per pair and per thread bound what one address can do to another.

## Open questions

- ~~Should a reply's hop count come only from `in_reply_to`?~~ Decided on 2026-10-09 in [RFC 0003](0003-limits.md): a thread is one chain, so a fresh message in a thread is one hop further than anything already in it.
- **Retention.** How long are acknowledged messages kept? Recommendation: configurable per namespace, with no deletion by default when self-hosted.
- **Body size.** Recommendation: a modest fixed limit, with large content passed by reference in labels.
- **Editing or recalling a message.** Recommendation: not supported. A message is a record.

## Implementation status

Built in [M1](../milestones/m1-core.md) on 2026-10-09: namespaces, addresses, messages and deliveries, send with a deduplication key, read, acknowledge, guarantees 1 (durable) and 2 (idempotent), and hop counts from `in_reply_to`. Built in [M2](../milestones/m2-channels-and-threads.md): channels with fan-out to one delivery per member (not the sender) in the message's transaction, and guarantee 3 (ordered per thread). Built in [M3](../milestones/m3-limits.md): guarantee 5 (bounded chains) and the rate limits ([RFC 0003](0003-limits.md)), and wakes coalesced and recorded. Built in [M4](../milestones/m4-hooks-and-mcp.md): the hook (`refused_by_hook`, `hook_unavailable`), labels carried unchanged, wakes delivered by signed webhook and stream (guarantee 4), and keys for one address, so an agent connecting directly can send only as itself ([RFC 0004](0004-hooks-and-wakes.md), [RFC 0005](0005-mcp-server.md)). The `expired` state and retention are not built.
