# ADR 0002: Go as the implementation language

- **Status:** Superseded by [ADR 0007](0007-rust-as-implementation-language.md)
- **Date:** 2026-10-03

## Context

agent-post is a network server with a database behind it. It should be easy to self-host, which means as few moving parts as possible. Its first users write their systems in Go, and an official Go SDK for the Model Context Protocol exists.

## Decision

We will write the server, the SDK, the MCP server and the CLI in Go, as one module.

## Consequences

- The server ships as a single static binary with no runtime to install.
- The Go SDK is native. SDKs for other languages will be generated from, or written against, the HTTP API.
- Contributors need Go. The project has no dependency on any one agent framework.
