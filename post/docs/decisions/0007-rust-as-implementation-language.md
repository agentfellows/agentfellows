# ADR 0007: Rust as the implementation language

- **Status:** Accepted
- **Date:** 2026-10-08
- **Supersedes:** [ADR 0002](0002-go-as-implementation-language.md)

## Context

agent-post was planned in Go ([ADR 0002](0002-go-as-implementation-language.md)). No code has been written. Its maintainer's other projects are written in Rust, and its maintainer reviews and learns from every line, so a second language doubles what has to be understood to maintain it. The libraries a mailbox server needs are mature in Rust: an async runtime (`tokio`), Postgres and SQLite drivers, HTTP servers, and the official MCP SDK (`rmcp`).

## Decision

agent-post is written in Rust, from its first line. The server, its store and its MCP server are Rust. The first client SDK is Rust; SDKs for other languages are clients of the HTTP API and come when they are needed.

The code is plain Rust, written to be read: concrete types and plain functions; generics, traits and macros only where they remove real repetition; few dependencies with minimal features; no `unsafe`.

## Consequences

- Nothing is rewritten: there is no code yet.
- The design records stand. Where they name Go, the Go SDK becomes the Rust SDK, and an embedded mode means inside another Rust program.
