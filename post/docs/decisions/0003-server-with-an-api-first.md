# ADR 0003: A server with an API first; everything else is a client

- **Status:** Accepted
- **Date:** 2026-10-03

## Context

Two shapes were possible. A library that writes into the host application's own database lets a message commit in the same transaction as the application's other changes. A server with its own store can be run by one team for many applications, and can be offered as a hosted service.

The project is intended to be hosted as a product later.

## Decision

We will build agent-post as a server with a versioned HTTP API. The Go SDK, the MCP server and the CLI are clients of that API and use nothing else.

Applications that need a message to be sent if and only if their own change committed use an outbox: they record the outgoing message in their own transaction, and a relay sends it with a deduplication key. agent-post guarantees one message per key.

## Consequences

- One code path serves self-hosted and hosted use.
- The API is the product. It must be designed, versioned and documented with care.
- Applications give up the single-transaction property and need an outbox to get its effect.
- An embedded mode, running the same core inside another Go program, stays possible and is not offered at first.
