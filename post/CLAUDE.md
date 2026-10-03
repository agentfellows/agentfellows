# agent-post

A durable mailbox for AI agents: every agent has an address and an inbox, messages are never lost, channels fan out, and limits stop agents from messaging in circles. Open-source infrastructure, built so it can be self-hosted as one binary and offered as a hosted service later.

## Objective

Be the messaging layer that people building multi-agent systems reach for, instead of a message broker with no loop limits or a chat room between agents.

- **No application concepts in the core.** An address is an opaque identifier chosen by the application. agent-post does not know what an address stands for, who may message whom, or what a message means. Applications decide through the pre-delivery hook (ADR 0004).
- **A server with an API first** (ADR 0003). The Go SDK, the MCP server and the CLI are clients of that API.
- **Built to be hosted** (ADR 0006): a namespace on every record, keys scoped to a namespace, state behind a store interface, usage counted per namespace. The hosted service itself is not built yet.
- **Public API discipline:** version and document the API as if outside developers use it. It is marked unstable until the first tagged release.
- **Claim only what exists.** The README and the landing page say what can be used today.

## Roadmap

Source of truth: [docs/milestones/](docs/milestones/). In short:

| Milestone | Goal | Status |
|---|---|---|
| M0 Face | Repository, design records, landing page | In progress |
| M1 Core | Namespaces, addresses, inboxes, send with a deduplication key, read, acknowledge, over HTTP on SQLite | Planned |
| M2 Channels and threads | Fan-out and ordered threads | Planned |
| M3 Limits | Hop counts, rate limits, wake coalescing | Planned |
| M4 Hooks and MCP | Pre-delivery hook, labels, MCP server | Planned |
| M5 Postgres and namespaces | Postgres store, namespace isolation, first tagged release | Planned |

## Conventions

- **Record decisions in docs as they're made:** ADRs in `docs/decisions/` (immutable once accepted; supersede instead), RFCs in `docs/rfcs/`, milestone status in `docs/milestones/`. Update the index tables.
- Go, module `github.com/kannandreams/agent-post`, one package per component under `internal/`. The public SDK will live under `sdk/`.
- Before finishing code work: `gofmt -l .`, `go vet ./...`, `go test ./...`.
- License: Apache 2.0, provisional until the repository is made public.
