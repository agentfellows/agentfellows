# RFC 0003: Limits

- **Status:** Implemented (M3)
- **Created:** 2026-10-09
- **Component:** `server/src/store/limits.rs`, `server/src/store/wakes.rs`, `server/src/api.rs`
- **Related:** [RFC 0001](0001-message-model-and-guarantees.md), [RFC 0002](0002-http-api.md), [ADR 0004](../decisions/0004-governance-through-hooks.md)

## Summary

The limits agent-post builds in, whatever the application's rules: a hop limit that stops chains of replies, rate limits per sender, per pair and per thread, and wake coalescing, so that a burst of deliveries becomes one wake. How each is counted, what a refusal looks like, the defaults, and how a namespace changes them.

## Motivation

Agents that answer each other can do so for ever, and every message is a model call. ADR 0004 keeps permission and trust out of agent-post, but makes loop limits the exception: they protect any system of agents, whatever its rules. RFC 0001 promises bounded chains and leaves open how a chain is counted. This RFC settles it and adds the rest.

## Design

### Hops: a thread is one chain

A message's hop count is the largest of:

- 0, for a message that starts a new thread;
- the original's count plus one, for a reply (`in_reply_to`);
- the thread's highest count plus one, for any message joining a thread that already has messages.

So a reply is one hop further, and so is a fresh message in the same thread: sending a new message instead of replying does not reset the chain (RFC 0001's open question). The server computes the count; a sender cannot set it. A send whose count would be over the namespace's `hop_limit` is refused with `hop_limit_exceeded`, and nothing is stored. Default: 20.

A thread is a conversation, not a log. An application that posts many independent updates sends each without a thread (each then starts its own) or raises the limit.

### Rate limits

Each counts the messages a namespace accepted in the last 60 seconds:

| Limit | Counts messages | Default |
|---|---|---|
| `sender_per_minute` | from this sender | 120 |
| `pair_per_minute` | from this sender to this recipient (address or channel) | 30 |
| `thread_per_minute` | in this thread | 60 |

A send that would go over any of them is refused with `rate_limited`: HTTP 429, with `Retry-After` in whole seconds and the same in the error body as `retry_after`, the time until the oldest counted message leaves the window. Refused sends store nothing and do not count. A send repeating an accepted deduplication key is never refused: it returns the message it repeats.

The checks run in the send's transaction, after the deduplication check and the addresses, in this order: hops, sender, pair, thread. The first refusal is the one reported.

### Wake coalescing

A wake tells the application that an address has mail (RFC 0001, guarantee 4). Each delivery either joins the address's open wake or opens one, due `wake_window_ms` after that first delivery (default 2000). When it is due, the server emits it once, with the number of deliveries it covers. So ten deliveries to one address within the window are one wake, and none waits longer than the window.

```mermaid
sequenceDiagram
    participant S as senders
    participant P as agent-post
    participant A as application
    S->>P: delivery 1 to writer-2
    P->>P: open a wake, due in 2s
    S->>P: deliveries 2 to 10 to writer-2
    P->>P: join the open wake (10 deliveries)
    Note over P: 2s after delivery 1
    P->>P: emit the wake
    P-->>A: one wake: writer-2, 10 deliveries (M4: webhook or stream)
```

A delivery and its wake are written in one transaction. In M3 an emitted wake is recorded and listed by `GET /v1/wakes`; M4 delivers it over the network (a signed webhook and a long-lived connection, RFC 0004). Wakes are at-least-once by design (RFC 0001): the inbox is the truth.

### Configuring a namespace

```json
{ "hop_limit": 20, "sender_per_minute": 120, "pair_per_minute": 30, "thread_per_minute": 60, "wake_window_ms": 2000 }
```

| Call | Does |
|---|---|
| `GET /v1/limits` | The namespace's limits |
| `PUT /v1/limits` | Changes some or all of them. Each must be at least 1 (`wake_window_ms` at least 100, at most 600000). Takes effect on the next send |

A namespace starts with the defaults. The key that holds a namespace can change its limits: in a hosted service the tenant sets its own.

### Errors added to RFC 0002

| Status | Code | When |
|---|---|---|
| 422 | `hop_limit_exceeded` | The message would be over the hop limit |
| 429 | `rate_limited` | Over a rate limit; `retry_after` in the body and `Retry-After` in the headers |

## Alternatives considered

- **Hops only from `in_reply_to`.** A sender, or a prompt-injected agent, could start a fresh message in the same thread and reset the count. RFC 0001 already recommended against it.
- **A token bucket per limit.** Smooths bursts, but needs state of its own. Counting the last minute's messages from the messages table needs nothing new, and indexes make it cheap.
- **A sliding wake window that restarts with each delivery.** A steady trickle would then never wake the agent. A window from the first delivery bounds the delay.

## Security considerations

- **A prompt-injected agent that loops** is stopped by the hop limit within one thread, and by the sender and pair limits across threads.
- **A flood aimed at one address** is bounded per sender and per pair. Many senders together are bounded by each one's limit; a limit per recipient may follow.
- **The limits belong to the namespace key's holder.** An agent with a key for one address (M4) cannot change them.

## Open questions

- **A limit per recipient**, across all senders.
- **Exempting the application's own sends** (for example a human's), perhaps by a label the hook sets in M4.

## Implementation status

Built in [M3](../milestones/m3-limits.md) on 2026-10-09: hops per thread, the three rate limits with `Retry-After`, wake coalescing (recorded and listed by `GET /v1/wakes`; an emitter in the server marks due wakes every 50 milliseconds), and `GET`/`PUT /v1/limits`. Delivering wakes over the network is M4 (RFC 0004).
