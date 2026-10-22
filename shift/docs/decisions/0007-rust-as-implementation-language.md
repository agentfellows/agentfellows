# ADR 0007: Rust as the implementation language

- **Status:** Accepted
- **Date:** 2026-10-08
- **Supersedes:** [ADR 0002](0002-go-as-implementation-language.md)

## Context

agent-shift was started in Go ([ADR 0002](0002-go-as-implementation-language.md)), on DBOS Transact's Go library. Its maintainer's other projects are written in Rust, and its maintainer reviews and learns from every line. Two languages double what has to be understood to maintain it.

The Rust libraries agent-shift needs are mature: `tokio`, `tokio-postgres`, `serde_json`. DBOS's Rust SDK is not (0.5, without transactional steps), but a spike showed agent-shift does not need a workflow engine at all ([ADR 0009](0009-a-state-machine-on-postgres.md)).

Nothing has been released, so the switch costs nothing to users.

## Decision

agent-shift is a Rust library. The Go version is kept as the reference until the Rust version passes every test the Go version passes, and differential tests against it. Then the Go version is removed. Only the Rust version is released.

The code is plain Rust, written to be read: concrete types and plain functions; generics, traits and macros only where they remove real repetition; few dependencies with minimal features; no `unsafe`.

## Consequences

- Rust programs embed agent-shift directly. Programs in other languages wait for a server mode, as before.
- M2 and later milestones are built in Rust.
- [RFC 0001](../rfcs/0001-shift-model-and-guarantees.md)'s model and guarantees stand. Its API sketch is in Go and will be restated in Rust when the Rust core lands.
