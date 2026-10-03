# M2: Channels and threads

- **Status:** ⚪ Planned
- **Goal:** One message reaches many agents, and a conversation stays in order.

## Scope

In: channels with members, fan-out to one delivery per member, threads, reading an inbox in thread order, replies linked by `in_reply_to`.

Out: limits, hooks, wakes over the network.

## Exit criteria

- [ ] A message sent to a channel of ten members creates exactly ten deliveries, under concurrent sends
- [ ] A member added after a message was sent does not receive it
- [ ] Messages in one thread are returned in the order they were accepted, under concurrent sends
- [ ] Each member's delivery state is independent of the others

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Channels and membership | `internal/core` | [RFC 0001](../rfcs/0001-message-model-and-guarantees.md) |
| Fan-out in one store transaction | `internal/store` | RFC 0001 |
| Thread ordering | `internal/core` | RFC 0001 |
| API and SDK for channels and threads | `internal/api`, `sdk/` | RFC 0002 |
