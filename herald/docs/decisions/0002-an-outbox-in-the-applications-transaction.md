# ADR 0002: The application says what happened, in its own transaction; agent-herald says how and when

- **Status:** Accepted
- **Date:** 2026-10-16

## Context

An agent system decides that a person must hear something at the moment it changes its own state: a task is escalated, a limit is reached, an approval is created. If the alert is sent from that code, it can be lost when the process stops before sending, or sent for a change that is then rolled back. If every part of the application chooses its own channel and timing, nobody can change how alerts reach people without changing code.

## Decision

We will split the work in two.

- **The application says what happened.** It writes a notice into agent-herald's outbox table, on its own Postgres, inside the transaction that makes the change. A notice has a kind, a severity (`info`, `action`, `urgent`), a title, a body, an optional link, an optional recipient, and a key that identifies the thing it is about.
- **agent-herald says how and when.** A worker reads the outbox and, by rules held as data, chooses the channel, holds a notice through quiet hours, gathers notices into a digest, and sends the same key again only after a set interval. It retries a failed delivery and records every attempt.

agent-herald knows notices, recipients, routes and channels. It does not know the application's concepts.

## Consequences

- A notice is sent if and only if the change that caused it committed, and it survives restarts.
- How people are told changes by editing rules, not code.
- The application needs Postgres, and calls agent-herald with its own transaction.
- Delivery is at least once: a channel may see a notice twice after a crash between sending and recording. Channels that accept an identifier use the notice's, so the person sees it once.
