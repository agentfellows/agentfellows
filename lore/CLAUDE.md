# agent-lore

Memory for agents: a Rust library where an application keeps short records an agent learned between runs, labelled by the trusted side, shared by scope, versioned, and recalled by search, on the application's own Postgres or in one SQLite file. Open-source infrastructure, written for strangers.

## Objective

Be the memory layer people building agent systems reach for, instead of a growing transcript or a memory service that rewrites itself with a model.

- **The agent proposes; the application labels and decides** (ADR 0002). Scopes and trust labels come from the trusted side, never from the agent.
- **Two stores behind one trait** (ADR 0003): Postgres, in the application's transaction, with row-level security; SQLite, one file and nothing to install.
- **Full-text search first** (ADR 0004). Embeddings are an optional plug-in, never the default.
- **Records are versioned, never edited in place,** so what an agent was shown can be read later as it was.
- **Claim only what exists.** The README says what can be used today.

## Never mention other private projects

This repository will be public. It must never name, describe or link to the private application that first uses it, or any other private project of the owner: not in code, comments, examples, tests, docs or commit messages. Examples use generic agents (a researcher, a support desk, a report writer).

## Conventions

- Record decisions in `docs/decisions/` as ADRs (immutable once accepted; supersede instead), and designs still being decided in `docs/rfcs/`. Update the index tables.
- Rust, edition 2024, one crate, features `postgres`, `sqlite` and `cli` (all default); `cli` builds the `agent-lore` program in `src/bin/agent-lore/` (the MCP server and the command line), whose arguments and JSON-RPC are written by hand with `serde_json`. Tests: `docker compose up -d --wait` starts Postgres on 127.0.0.1:5438; `cargo test`. Each Postgres test makes a database of its own; SQLite tests run in memory. Behaviours every store must have are written once in `tests/common/behaviour.rs` and run on both.
- License: Apache 2.0.

## Commit messages

[Conventional Commits](https://www.conventionalcommits.org), checked by a `commit-msg` hook in `.githooks/`. Enable it once per clone: `git config core.hooksPath .githooks`.

- **Form:** `type(scope): description`. Types: `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`, `revert`, `style`. The scope is optional and lowercase.
- **Description:** imperative, lowercase unless it starts with a name, no full stop, subject at most 72 characters. Name the governing record when there is one.
- **Body,** after a blank line, wrapped at 72: why, and what the diff does not show.
- **One topic per commit;** merge with rebase, not squash.
- **No attribution lines.** The hook refuses them.
- **Never name the private applications that use this project.** List them in `.git/forbidden-names`, a local file that is not committed, and the hook refuses any message that names them.

## Idiomatic, plain Rust

The maintainer reads this code to learn Rust:

- Idiomatic Rust, kept plain: `Result` and `?`, enums with `match`, `Option`, iterators, derives, the standard traits, and a trait where callers must plug something in (`Store`). No generic abstractions, trait hierarchies or macros of our own until a second real use needs them.
- Explicit types at public boundaries. Small modules. No `unsafe`.
- Comments say why, and explain a construct a newcomer may not know the first time a file uses it.
- Few dependencies with minimal features: `tokio`, `tokio-postgres`, `deadpool-postgres`, `rusqlite` (bundled, for FTS5), `sha2` for the pack log's hash, `serde_json` for the program. No compile-time-checked SQL macros.
- Before finishing: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. Builds are capped at 4 parallel jobs in `.cargo/config.toml`.
