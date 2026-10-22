# ADR 0003: A library first, on the application's own database

- **Status:** Accepted
- **Date:** 2026-10-06

## Context

Two shapes were possible. A server with its own store can be run by one team for many applications and in many languages. A library that runs inside the application and keeps its state in the application's database lets a wake commit in the same transaction as the application's own change.

That property matters here more than anywhere. "A task was assigned" and "its agent was woken" must both happen or neither. With a separate server, every application needs an outbox and a relay to get that, and gets it only eventually.

## Decision

We will build agent-shift as a Go library that runs inside the application. Its state lives in the application's Postgres database, in its own schema. Every operation that writes can take the application's open transaction.

A server mode, with an HTTP API over the same core, may follow for programs not written in Go and for hosting. It is not offered at first.

## Consequences

- No extra process to run, monitor or secure.
- A wake commits with the application's change, and record writes are exactly once.
- Only Go programs can use it at first.
- The application owns the database, so it applies agent-shift's schema with its own migrations, and gives its runtime role only the rights agent-shift needs ([RFC 0001](../rfcs/0001-shift-model-and-guarantees.md)).
- Running many applications on one agent-shift, or offering it hosted, waits for the server mode.
