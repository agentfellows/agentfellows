# agent-shift

Durable shifts for AI agents: a Rust library that turns events into agent runs (shifts), merges bursts of wakes, runs at most one shift per lane of an agent's work at a time, asks the application's gate before each shift, and keeps waits and schedules through crashes, restarts and deploys. A state machine on the application's own Postgres, with no workflow engine. Open-source infrastructure, written for strangers.

## Objective

Be the layer people building agent systems reach for between "something happened" and "the agent ran", instead of a hand-written loop over a job queue.

- **No application concepts in the core.** An agent is an opaque identifier chosen by the application. agent-shift does not know what an agent is for, who may wake it, or what a wake means. The application decides through its gate and runs agents through its executor (ADR 0005).
- **A library first** (ADR 0003), embedded in the application and on its database, so a wake commits with the application's own change. A server mode may follow.
- **A scheduler, not a workflow engine** (ADR 0008): no durable steps, replay or versioning. Multi-step work belongs to an engine inside the executor.
- **Public API discipline:** document the Rust API as if outside developers use it. It is marked unstable until the first tagged release.
- **Claim only what exists.** The README says what can be used today.

## Never mention other private projects

This repository will be public. It must never name, describe or link to the private application that first uses it, or any other private project of the owner: not in code, comments, examples, tests, docs or commit messages. Examples use generic agents (a support desk, a code reviewer, a report writer). Needs are stated in general terms.

## Roadmap

Source of truth: [docs/milestones/](docs/milestones/). In short:

| Milestone | Goal | Status |
|---|---|---|
| M0 Face | Repository, design records | Done |
| M1 Core | Wakes, merged bursts, one shift per agent, gate, executor, record, on Postgres | Done |
| M2 Waits and schedules | Durable waits for signals and times, cron schedules, self-scheduling | Done |
| M3 Control | Pause, resume, cancel, queries over the records | Done |
| M4 Comparison and public release | First real use, hands-on comparison, examples, v0.1.0, public | Planned |
| M5 Lanes, limits and SQLite | Lanes (built), keyed limits, fairness, SQLite for one process, v0.2.0 | In progress |

## Conventions

- **Record decisions in docs as they're made:** ADRs in `docs/decisions/` (immutable once accepted; supersede instead), RFCs in `docs/rfcs/`, milestone status in `docs/milestones/`. Update the index tables.
- **Rust** (ADR 0007), a state machine on the application's Postgres (ADR 0009, RFC 0002). Two crates in the AgentFellows workspace: `agent-shift` (the library) and `system-tests` (not published: a worker binary and the crash, kill-point, stress and scenario tests). Kill points sit behind the `test-hooks` feature, which only `system-tests` enables. The Go version on DBOS that the Rust one replaced is in history at the tag `go-reference`.
- Tests: `docker compose up -d --wait` starts Postgres on 127.0.0.1:5434; `cargo test -p agent-shift -p system-tests`. The Postgres-restart test needs `AGENT_SHIFT_TEST_PG_CONTAINER` and runs alone (CI gives it its own step). `testdata/scenarios/*.expected.json` are the expected results of the shared scenarios; change one only with a reason in the commit.
- License: Apache 2.0 (confirmed 2026-10-07).

## Commit messages

[Conventional Commits](https://www.conventionalcommits.org), checked by a `commit-msg` hook in `.githooks/`. Enable it once per clone: `git config core.hooksPath .githooks`. Commits made before 2026-10-06 used an older style and stay as they are.

- **Form:** `type(scope): description`. Types: `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`, `revert`, `style`. The scope is optional, lowercase, and names the part changed. A `!` before the colon marks a breaking change.
- **Description:** imperative, lowercase unless it starts with a name, no full stop. The whole subject is at most 72 characters.
- **Examples:** `feat: merge wakes per agent before queueing shifts`, `fix(runtime): stop a lost shift's run`, `docs: accept RFC 0001 for the M1 scope`.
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
- Few dependencies with minimal features: `tokio`, `tokio-postgres`, `deadpool-postgres`, `serde_json`, and `jiff` for time zones (cron is parsed by our own `cron.rs`). No compile-time-checked SQL macros.
- Before finishing: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. While working: `cargo check`. Builds are capped at 4 parallel jobs in `.cargo/config.toml`.
