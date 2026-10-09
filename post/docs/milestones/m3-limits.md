# M3: Limits

- **Status:** ✅ Done (2026-10-09)
- **Goal:** Agents cannot message each other in circles, and a burst of messages causes one wake.

This is the milestone that makes agent-post a mailbox *for agents*.

## Scope

In: hop counts computed by the server, a hop limit per namespace, rate limits per sender, per pair of addresses and per thread, wake coalescing with a configurable window, refusals with reason codes.

Out: the pre-delivery hook, delivering wakes over the network.

## Exit criteria

- [x] Two test agents that always reply to each other are stopped at the hop limit, and the refused send returns `hop_limit_exceeded` (`server/tests/limits.rs`: `two_agents_replying_for_ever_stop_at_the_hop_limit`: hops 0 to 20 accepted, the 21st refused)
- [x] Starting a new message in the same thread does not reset the chain (`a_fresh_message_in_a_thread_continues_its_chain`)
- [x] A sender over its rate limit is refused with `rate_limited` and told when it may retry (`senders_pairs_and_threads_over_their_rate_are_told_when_to_retry`, for the pair and thread limits too, and the 429 with `Retry-After` on the wire)
- [x] Ten deliveries to one address within the window produce one wake (`ten_deliveries_within_the_window_make_one_wake`: ten spread over 400 milliseconds, one wake held for the full 600-millisecond window)
- [x] Limits are configurable per namespace and have safe defaults (`limits_belong_to_a_namespace_and_start_safe`)

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Hop counting | `server/src/store/limits.rs`, `messages.rs` | [RFC 0003](../rfcs/0003-limits.md) |
| Rate limits | `server/src/store/limits.rs` | [RFC 0003](../rfcs/0003-limits.md) |
| Wake coalescing | `server/src/store/wakes.rs`, `server/src/server.rs` | [RFC 0003](../rfcs/0003-limits.md) |
| Reason codes in the API | `server/src/api.rs` | [RFC 0001](../rfcs/0001-message-model-and-guarantees.md) |

Mutation-checked: hops counted from replies only, no rate check, no wake window, and never joining an open wake each fail a test. The M2 thread-order test now raises its hop limit, since forty messages in one thread are a chain of forty.
