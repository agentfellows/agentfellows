# RFC 0001: The first version

- **Status:** Accepted; built on 2026-10-17
- **Date:** 2026-10-16

## Summary

The smallest agent-herald that one application can depend on: the outbox, rules for quiet hours, digests and repeats, recipients and their channels, a worker that delivers with retries and records every attempt, acknowledgements, and one channel, the feed ([ADR 0004](../decisions/0004-a-feed-channel-first.md)).

agent-herald tells people. It never tells an agent: agents that must act are woken by the application's own scheduler, and agents that talk to each other use a mailbox made for that.

## The model

```mermaid
flowchart LR
    App[Application transaction] -->|notify| N[notices]
    N -->|route: rule + recipient| D[deliveries, one per channel]
    D -->|compose when due| M[messages: one notice, or a digest]
    M -->|send, retry| C[Channel]
    M --> A[attempts]
    C --> F[feed: read by the app's clients]
```

1. **A notice** says what happened: a kind, a severity (`info`, `action`, `urgent`), a title, a body, an optional link, an optional recipient and an optional key naming the thing it is about.
2. **Routing** decides when, by the first rule that matches the notice, and where, by the recipient's channels. A notice with the same recipient and key as one routed within the rule's interval, and not yet acknowledged, is suppressed.
3. **A delivery** is one notice for one of the recipient's channels, due now, at the end of quiet hours, or at the next digest.
4. **A message** is what one channel is given: one notice, or a digest gathering every digest delivery due for a recipient and channel.
5. **An attempt** records each try to send a message.

## The pieces

1. **Schema.** Installed into the application's database by `migrate`, as the role that owns it, in its own schema, `agent_herald`: `notices`, `recipients`, `recipient_channels`, `rules`, `deliveries`, `messages`, `attempts`. `grant_sql(role)` lets the application's role select, insert and update; it never deletes, except a recipient's channels and rules, which are settings.
2. **Writing a notice.** `notify(&transaction, &Notice)`, inside the application's transaction ([ADR 0002](../decisions/0002-an-outbox-in-the-applications-transaction.md)).
3. **Rules as data.** A rule matches a kind, a severity, both or neither, in the order of its position, and says how: `now` (sent at once, also in quiet hours), `held` (sent at once, or when the recipient's quiet hours end) or `digest` (gathered into the recipient's next digest). It also says how long a key stays quiet after it is sent (one hour by default). A notice no rule matches is sent `held`.
4. **Recipients as data.** A recipient is a name the application gives, such as `owner` or `on-call`. agent-herald keeps its time zone, its quiet hours, its digest time and its channels, each with an address. A notice with no recipient goes to the default recipient the application sets. A recipient with no channels is told nothing, and the notice is recorded as routed to none.
5. **The worker.** Started by the application on its runtime. Each pass routes new notices, composes the deliveries that are due into messages, and sends the messages that are due, each step claimed with `FOR UPDATE SKIP LOCKED` so several workers never route, compose or send one thing twice. A failed send is retried with backoff up to a limit, then left `failed` for the application to show. `Worker::sent` reports each message sent, so a waiting client can be answered at once.
6. **Acknowledgement.** `acknowledge(key)` or `acknowledge_notice(id)` marks notices seen: their deliveries not yet sent are cancelled, and the key may be said again at once.
7. **The feed channel.** Sending to it only records the message as sent. `feed(recipient, after)` returns the recipient's sent feed messages after a cursor, each with the notices it carries.

## Answers to the open questions

1. **Digests:** one per recipient for each channel.
2. **Recipients:** names the application gives; agent-herald keeps their addresses, so adding a phone is a row, not a code change.
3. **Escalation ladders:** they stay in the application. agent-herald sends a notice and records whether it was acknowledged; an application that wants a second person told when the first does not answer writes a second notice.

## Tests

On Postgres: a notice written in a rolled-back transaction is never sent; one written in a committed one is sent once, and a second worker does not send it again; quiet hours hold an `action` notice and let an `urgent` one through; digest notices are gathered into one message at the digest time; a key is not repeated within its interval; an acknowledged key is said again, and its held deliveries are cancelled; a failing channel is retried and then left failed; the feed returns what was sent, after its cursor.

## Not in the first version

ntfy, email and a platform's push, each one more adapter ([ADR 0003](../decisions/0003-channels-behind-one-trait.md)); repeating a notice until it is acknowledged.
