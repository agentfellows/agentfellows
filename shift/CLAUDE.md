# agent-shift

Durable shifts for AI agents: a Go library that turns events into agent runs (shifts), merges bursts of wakes, runs at most one shift per agent at a time, asks the application's gate before each shift, and keeps waits and schedules through crashes, restarts and deploys. Built on DBOS Transact, on the application's own Postgres. Open-source infrastructure, written for strangers.

## Objective

Be the layer people building agent systems reach for between "something happened" and "the agent ran", instead of a hand-written loop over a job queue.

- **No application concepts in the core.** An agent is an opaque identifier chosen by the application. agent-shift does not know what an agent is for, who may wake it, or what a wake means. The application decides through its gate and runs agents through its executor (ADR 0005).
- **A library first** (ADR 0003), embedded in the application and on its database, so a wake commits with the application's own change. A server mode may follow.
- **DBOS stays behind one internal package** (ADR 0004), so the engine could be replaced.
- **Public API discipline:** document the Go API as if outside developers use it. It is marked unstable until the first tagged release.
- **Claim only what exists.** The README says what can be used today.

## Never mention other private projects

This repository will be public. It must never name, describe or link to the private application that first uses it, or any other private project of the owner: not in code, comments, examples, tests, docs or commit messages. Examples use generic agents (a support desk, a code reviewer, a report writer). Needs are stated in general terms.

## Roadmap

Source of truth: [docs/milestones/](docs/milestones/). In short:

| Milestone | Goal | Status |
|---|---|---|
| M0 Face | Repository, design records | In progress |
| M1 Core | Wakes, merged bursts, one shift per agent, gate, executor, record, on Postgres | Planned |
| M2 Waits and schedules | Durable waits for signals and times, cron schedules, self-scheduling | Planned |
| M3 Control | Pause, resume, cancel, caps, fairness | Planned |
| M4 First release | SQLite, examples, documentation, tagged release | Planned |

## Conventions

- **Record decisions in docs as they're made:** ADRs in `docs/decisions/` (immutable once accepted; supersede instead), RFCs in `docs/rfcs/`, milestone status in `docs/milestones/`. Update the index tables.
- Go, module `github.com/kannandreams/agent-shift`. The public API is the root package `shift`; internals under `internal/`, with every DBOS call in `internal/engine`.
- Before finishing code work: `gofmt -l .`, `go vet ./...`, `go test ./...`. Tests that need Postgres skip when it is not reachable.
- License: Apache 2.0, provisional until the repository is made public.
