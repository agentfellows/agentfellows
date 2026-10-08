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
| M0 Face | Repository, design records | Done |
| M1 Core | Wakes, merged bursts, one shift per agent, gate, executor, record, on Postgres | Done |
| M2 Waits and schedules | Durable waits for signals and times, cron schedules, self-scheduling | Planned |
| M3 Control | Pause, resume, cancel, queries over the records | Planned |
| M4 Comparison and public release | First real use, hands-on comparison, examples, v0.1.0, public | Planned |
| M5 SQLite and fairness | SQLite for one process, fairness, caps per group, v0.2.0 | Planned |

## Conventions

- **Record decisions in docs as they're made:** ADRs in `docs/decisions/` (immutable once accepted; supersede instead), RFCs in `docs/rfcs/`, milestone status in `docs/milestones/`. Update the index tables.
- **Rust** (ADR 0007). The core is a state machine on the application's Postgres, with no workflow engine (ADR 0009), and agent-shift is a scheduler, not a workflow engine (ADR 0008). The Go version (root package `shift`, `internal/`, on DBOS) is the reference until the Rust version passes the same tests and differential tests against it; then it is removed. Only the Rust version is released.
- Rust: the workspace in `rust/` (crate `agent-shift`, and `system-tests` with the worker binary and the crash, kill-point and stress tests). The kill points sit behind the `test-hooks` feature, which only `system-tests` enables. See `rust/README.md`.
- Go, while it remains: `gofmt -l .`, `go vet ./...`, `go test ./...`. Tests that need Postgres skip when it is not reachable.
- Tests: `docker compose up -d --wait` starts Postgres on 127.0.0.1:5434. `internal/testdb` gives each test its own database, with an owner role that applies the schema and a runtime role that can only read and write rows. `internal/crashtest` runs a worker as a separate process so a test can kill it with SIGKILL and start it again. CI (`.github/workflows/ci.yml`) sets `AGENT_SHIFT_REQUIRE_DB`, so a test that cannot reach Postgres fails there instead of skipping.
- License: Apache 2.0 (confirmed 2026-10-07).

## Commit messages

[Conventional Commits](https://www.conventionalcommits.org), checked by a `commit-msg` hook in `.githooks/`. Enable it once per clone: `git config core.hooksPath .githooks`. Commits made before 2026-10-06 used an older style and stay as they are.

- **Form:** `type(scope): description`. Types: `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`, `revert`, `style`. The scope is optional, lowercase, and names the part changed. A `!` before the colon marks a breaking change.
- **Description:** imperative, lowercase unless it starts with a name, no full stop. The whole subject is at most 72 characters.
- **Examples:** `feat: merge wakes per agent before queueing shifts`, `fix(engine): pin the application version`, `docs: accept RFC 0001 for the M1 scope`.
- **Name the governing record** in the description when there is one.
- **Body,** after a blank line, wrapped at 72: why the change was made, and what the diff does not show (a decision, a finding, a check that was run). Leave it out only when the subject says everything.
- **One topic per commit.** Split mixed work into separate commits, and keep them separate when merging (rebase, not squash).
- **No attribution lines:** no `Co-Authored-By`, no "Generated with" footers. Commits are authored by the owner alone. The hook refuses them.
- **Never name the private applications that use this project.** List them, one per line, in `.git/forbidden-names`, a local file that is not committed, and the hook refuses any message that names them.

## Idiomatic, plain Rust

The maintainer reads this code to learn Rust:

- Write idiomatic Rust, kept plain. Use the standard idioms freely: `Result` and `?`, enums with `match`, `Option`, iterators, derives, the standard traits, and a trait where callers must plug something in. Do not add our own generic abstractions, trait hierarchies or macros until a second real use needs them. When two forms are equally idiomatic, choose the clearer one.
- Explicit types at public boundaries and wherever inference would hide what something is. Small modules. No `unsafe`.
- Comments say why, and explain a construct a newcomer may not know the first time a file uses it.
- Few dependencies with minimal features: `tokio`, `tokio-postgres`, `deadpool-postgres`, `serde_json`. No compile-time-checked SQL macros.
- Before finishing: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. While working: `cargo check`. Builds are capped at 4 parallel jobs in `.cargo/config.toml`.
