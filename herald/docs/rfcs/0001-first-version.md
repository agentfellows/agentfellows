# RFC 0001: The first version

- **Status:** Draft
- **Date:** 2026-10-16

## Summary

The smallest agent-herald that one application can depend on: the outbox, rules for routing, quiet hours, digests and repeats, a worker that delivers with retries and records every attempt, acknowledgements, and one channel, ntfy.

## The pieces

1. **Schema.** Installed into the application's database by a `migrate` function, in its own schema, `agent_herald`: `notices` (the outbox), `deliveries` (each attempt, per channel), `rules`. The application's role may insert notices and read everything; it never deletes.
2. **Writing a notice.** `herald::notify(&transaction, Notice { kind, severity, title, body, link, recipient, key })`, inside the application's transaction (ADR 0002).
3. **Rules as data.** A rule matches on kind or severity and names a channel, and whether the notice is sent at once, held through quiet hours, or gathered into a digest. Quiet hours and the digest's time are in a time zone. A key is sent again only after its interval. A notice no rule matches goes to a default route the application sets.
4. **The worker.** Started by the application on its runtime. It claims due notices with `FOR UPDATE SKIP LOCKED`, so several workers never send one twice, delivers them, records each attempt, and retries with backoff up to a limit. A failure after the limit is recorded and left for the application to show.
5. **Acknowledgement.** `herald::acknowledge(key)` stops repeats of a key until something new is said about it. The ntfy adapter can add an action button that calls an address the application provides.
6. **The ntfy channel.** Address, topic, publish token; severity mapped to ntfy's priority; the link as the click action; the notice's identifier as the message identifier.

## Tests

On Postgres, as agent-shift and agent-coffer test: a notice written in a rolled-back transaction is never sent; one written in a committed one is sent once, after a worker restart too; quiet hours hold an `action` notice and let an `urgent` one through; a key is not repeated within its interval; an acknowledged key stops repeating; ntfy is checked against a stand-in server.

## Open questions

1. Digests: one message per channel, or one per recipient.
2. Recipients: names the application gives, or addresses agent-herald keeps.
3. Whether escalation ladders (notify one person, then another if nobody acknowledges) belong here or in the application.
