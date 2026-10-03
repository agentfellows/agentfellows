# M3: Limits

- **Status:** ⚪ Planned
- **Goal:** Agents cannot message each other in circles, and a burst of messages causes one wake.

This is the milestone that makes agent-post a mailbox *for agents*.

## Scope

In: hop counts computed by the server, a hop limit per namespace, rate limits per sender, per pair of addresses and per thread, wake coalescing with a configurable window, refusals with reason codes.

Out: the pre-delivery hook, delivering wakes over the network.

## Exit criteria

- [ ] Two test agents that always reply to each other are stopped at the hop limit, and the refused send returns `hop_limit_exceeded`
- [ ] Starting a new message in the same thread does not reset the chain
- [ ] A sender over its rate limit is refused with `rate_limited` and told when it may retry
- [ ] Ten deliveries to one address within the window produce one wake
- [ ] Limits are configurable per namespace and have safe defaults

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Hop counting | `internal/limits` | RFC 0003 (to write) |
| Rate limits | `internal/limits` | RFC 0003 |
| Wake coalescing | `internal/wakes` | RFC 0003 |
| Reason codes in the API | `internal/api` | [RFC 0001](../rfcs/0001-message-model-and-guarantees.md) |
