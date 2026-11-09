# agent-post

A durable mailbox for AI agents: every agent has an address and an inbox, messages are never lost, channels fan out, and limits stop agents from messaging in circles. Open-source infrastructure, built so it can be self-hosted as one binary and offered as a hosted service later.

## Objective

Be the messaging layer that people building multi-agent systems reach for, instead of a message broker with no loop limits or a chat room between agents.

- **No application concepts in the core.** An address is an opaque identifier chosen by the application. agent-post does not know what an address stands for, who may message whom, or what a message means. Applications decide through the pre-delivery hook (ADR 0004).
- **A server with an API first** (ADR 0003). The Rust SDK, the MCP server and the CLI are clients of that API.
- **Built to be hosted** (ADR 0006): a namespace on every record, keys scoped to a namespace, state behind a store interface, usage counted per namespace. The hosted service itself is not built yet.
- **Public API discipline:** version and document the API as if outside developers use it. It is marked unstable until the first tagged release.
- **Claim only what exists.** The README and the landing page say what can be used today.

## Roadmap

Source of truth: [docs/milestones/](docs/milestones/). In short:

| Milestone | Goal | Status |
|---|---|---|
| M0 Face | Repository, design records, landing page | In progress |
| M1 Core | Namespaces, addresses, inboxes, send with a deduplication key, read, acknowledge, over HTTP on SQLite | Done |
| M2 Channels and threads | Fan-out and ordered threads | Done |
| M3 Limits | Hop counts, rate limits, wake coalescing | Done |
| M4 Hooks and MCP | Pre-delivery hook, labels, MCP server | Done |
| M5 Postgres and namespaces | Postgres store, namespace isolation, first tagged release | Built; the release waits for the owner |
| M6 Rooms | A team's notice board: members read when they choose; only tagged members are woken (RFC 0008) | Done |

## Conventions

- **Record decisions in docs as they're made:** ADRs in `docs/decisions/` (immutable once accepted; supersede instead), RFCs in `docs/rfcs/`, milestone status in `docs/milestones/`. Update the index tables.
- Rust (ADR 0007), from the first line. Two crates in the AgentFellows workspace: `server` (crate `agent-post`: `model`, `store` on SQLite or Postgres through `store/db.rs` (one set of queries, RFC 0006; split by topic: `schema`, `addresses`, `channels`, `rooms`, `messages`, `limits`, `wakes`, `hooks`), `api` on axum, `server` (the `App` state, the API, the wake emitter and the webhook sender), `hooks` (signed calls to the application), `mcp` (the MCP server, RFC 0005), and `main.rs`, the binary that serves and is also the command-line client) and `sdk/rust` (crate `agent-post-client`, the SDK the CLI uses). The API is RFC 0002.
- **As a library** (the repository's RFC 0021 and ADR 0001): in an application's Postgres database its tables are in the schema `agent_post`, installed by `store::migrate_in` in the application's migration transaction, with `schema_readers` and `OLDEST_READER`, and `store::grant_sql` for the role the application runs as. `Store::open(&store::in_schema(url))` opens it there: a connection whose schema is `agent_post` only checks the schema may be used, never migrates it. The server on its own keeps migrating its own database as before. The `server` feature, on by default, is the HTTP server, MCP server, console and program; an application using the library turns it off with `default-features = false`.
- Tests: `cargo test -p agent-post -p agent-post-client` on SQLite; with `docker compose up -d --wait` and `AGENT_POST_TEST_POSTGRES=postgres://postgres:postgres@127.0.0.1:5435/postgres`, the same tests on Postgres, plus the two-process test; with `AGENT_POST_TEST_LIBRARY=1` as well, every test runs over the library, its tables installed by `migrate_in` in their own schema, and `tests/library.rs` checks the library's rules. CI runs both. `server/tests/api.rs` runs the server in process through the SDK; `server/tests/process.rs` runs the binary and kills it. No database server needed: each test makes its own SQLite file.
- The console, `console/` (RFC 0007): Vite, React, TypeScript, plain CSS, pnpm. `pnpm lint`, `typecheck`, `test`, `build` in it; `build` writes `console/dist`, which `server/build.rs` embeds into the binary and `server/src/console.rs` serves outside `/v1`. Monochrome, hairline borders, one accent colour, JetBrains Mono, light by default and dark with the system.
- Explainer pages with diagrams for what is built: [docs/how-it-works.md](docs/how-it-works.md).
- License: Apache 2.0 (confirmed 2026-10-07).

## Commit messages

[Conventional Commits](https://www.conventionalcommits.org), checked by a `commit-msg` hook in `.githooks/`. Enable it once per clone: `git config core.hooksPath .githooks`. Commits made before 2026-10-06 used an older style and stay as they are.

- **Form:** `type(scope): description`. Types: `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`, `revert`, `style`. The scope is optional, lowercase, and names the part changed. A `!` before the colon marks a breaking change.
- **Description:** imperative, lowercase unless it starts with a name, no full stop. The whole subject is at most 72 characters.
- **Examples:** `feat(api): add send with a deduplication key`, `feat(store): add the Postgres implementation`, `docs: record RFC 0002`.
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
- Few dependencies with minimal features, and the same ones as the maintainer's other Rust projects where they fit: `tokio`, `tokio-postgres`, `serde_json`. No compile-time-checked SQL macros.
- Before finishing: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. While working: `cargo check`. Builds are capped at 4 parallel jobs in `.cargo/config.toml`.
