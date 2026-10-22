# ADR 0003: Channels behind one trait, ntfy first

- **Status:** Accepted; its first adapter, ntfy, superseded by [ADR 0004](0004-a-feed-channel-first.md)
- **Date:** 2026-10-16

## Context

People are reached in different ways: a push to a phone, an email, a chat message, a webhook into another system, an application's own push. Each has its own format, limits and credentials, and a team will want to add one without touching the rest. A single hub that forwards to the others would hide whether a message reached its destination, and give every channel the same plain text.

## Decision

We will deliver through a `Channel` trait: one adapter per service, each formatting a notice its own way and reporting whether the service accepted it. The application registers the channels it uses and gives each its credentials; agent-herald does not store secrets.

The first adapter is ntfy, which a team can run itself: a notice becomes one HTTPS request to a topic, with its title, its priority from the severity, a click link, and the notice's identifier so a repeat is recognised. Later adapters follow the same trait.

## Consequences

- Adding a channel is one adapter; routes, outbox and record are unchanged.
- Each delivery is recorded per channel, so a team can see where a notice went.
- An application that runs ntfy itself decides how phones reach it; agent-herald only needs its address and a token that may publish.
