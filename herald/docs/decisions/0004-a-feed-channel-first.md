# ADR 0004: A feed channel first, read by the application's own clients

- **Status:** Accepted
- **Date:** 2026-10-17
- **Supersedes:** the first adapter named in [ADR 0003](0003-channels-behind-one-trait.md); the `Channel` trait stands

## Context

ADR 0003 made ntfy the first channel. The first application to use agent-herald has its own desktop app, and will have its own phone app, and its people should not have to install, sign in to or run another service to be told something. Its app already asks its server for what it shows. A team that runs a server for push, and has nobody who uses it, would carry an adapter only a stand-in server ever calls.

## Decision

We will make the first channel a feed. Delivering a message to the feed records it as sent, and the application's own clients read the feed with a cursor (`feed(recipient, after)`), through the application's API and its own sign-in. Rules, quiet hours, digests and repeats apply to the feed as to any other channel, so a client shows what agent-herald decided to send, when it decided to send it, and never decides anything itself.

The feed is the record a person can always come back to. A push channel added later, such as a platform's push to a phone, rings the bell; the feed holds what was said.

ntfy stays a channel agent-herald may offer, built when someone will use it.

## Consequences

- An application with its own client needs no new service and no new secret to tell its people something.
- A client that only polls the feed is told late when its platform slows it down, such as a hidden desktop window. The worker reports each message it sends (`Worker::sent`), so the application's API can answer a waiting request at once instead of on the next poll.
- The first release ships one channel; ntfy, email and a platform's push each come as one more adapter.
