# ADR 0002: Go as the implementation language

- **Status:** Superseded by [ADR 0007](0007-rust-as-implementation-language.md)
- **Date:** 2026-10-06

## Context

agent-shift runs inside the programs that coordinate agents: control planes, API servers, workers. Those are commonly written in Go, and the durable workflow library it builds on has a mature Go implementation on Postgres.

## Decision

We will write agent-shift in Go, as a library with a small public package at the module root.

## Consequences

- Go programs embed it directly, with no extra process.
- Programs in other languages cannot use it until a server mode exists ([ADR 0003](0003-library-first.md)).
- The public API follows Go conventions: a `context.Context` first, errors returned, no global state.
