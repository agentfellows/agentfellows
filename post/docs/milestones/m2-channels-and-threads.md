# M2: Channels and threads

- **Status:** ✅ Done (2026-10-09)
- **Goal:** One message reaches many agents, and a conversation stays in order.

## Scope

In: channels with members, fan-out to one delivery per member, threads, reading an inbox in thread order, replies linked by `in_reply_to`.

Out: limits, hooks, wakes over the network.

## Exit criteria

- [x] A message sent to a channel of ten members creates exactly ten deliveries, under concurrent sends (`server/tests/channels.rs`: thirty concurrent sends, each with ten deliveries)
- [x] A member added after a message was sent does not receive it (`membership_counts_at_the_moment_of_sending`, which also checks a removed member keeps its mail)
- [x] Messages in one thread are returned in the order they were accepted, under concurrent sends (`a_thread_keeps_the_order_messages_were_accepted_in`: forty concurrent sends, from the thread and from each inbox)
- [x] Each member's delivery state is independent of the others (`each_members_delivery_has_its_own_state`)

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Channels and membership | `server/src/store/channels.rs` | [RFC 0001](../rfcs/0001-message-model-and-guarantees.md) |
| Fan-out in one store transaction | `server/src/store/messages.rs` | RFC 0001 |
| Thread ordering | `server/src/store/messages.rs` | RFC 0001 |
| API and SDK for channels and threads | `server/src/api.rs`, `sdk/rust` | [RFC 0002](../rfcs/0002-http-api.md) |

Decided while building: channels and addresses share names (`name_taken`), and a sender does not receive its own channel message. Mutation-checked: a single delivery per message, the sender mailing itself, and an inbox out of order each fail a test.
