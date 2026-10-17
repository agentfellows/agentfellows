# agent-herald

Notices from agent systems to the people they work for: a Rust library where the application writes a notice into an outbox on its own Postgres, in the same transaction as the change that caused it, and agent-herald delivers it through channels behind one trait, by rules held as data, with retries, a record of every attempt, and acknowledgements. Open-source infrastructure, written for strangers.

## Objective

Be the layer people building agent systems reach for to tell a person something, instead of sending alerts from wherever the event happens.

- **The application says what; agent-herald says how and when** (ADR 0002). It knows notices, people, routes and channels, never the application's own concepts.
- **The outbox is in the application's transaction** (ADR 0002). A notice is sent if and only if its change committed.
- **Channels behind one trait** (ADR 0003), a feed the application's own clients read first (ADR 0004). A channel's credentials are given by the application; agent-herald does not store secrets.
- **A library first,** on the application's database.
- **Claim only what exists.** The README says what can be used today.

## Never mention other private projects

This repository will be public. It must never name, describe or link to the private application that first uses it, or any other private project of the owner: not in code, comments, examples, tests, docs or commit messages. Examples use generic agents (a support desk, a researcher, a report writer).

## Conventions

- Record decisions in `docs/decisions/` as ADRs (immutable once accepted; supersede instead), and designs still being decided in `docs/rfcs/`. Update the index tables.
- Rust, edition 2024, one crate. Tests: `docker compose up -d --wait` starts Postgres on 127.0.0.1:5437; `cargo test`. Each test makes a database of its own.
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

- Idiomatic Rust, kept plain: `Result` and `?`, enums with `match`, `Option`, iterators, derives, the standard traits, and a trait where callers must plug something in (`Channel`). No generic abstractions, trait hierarchies or macros of our own until a second real use needs them.
- Explicit types at public boundaries. Small modules. No `unsafe`.
- Comments say why, and explain a construct a newcomer may not know the first time a file uses it.
- Few dependencies with minimal features: `tokio`, `tokio-postgres`, `deadpool-postgres`, `serde_json`, `jiff` for time zones; `reqwest` (rustls) when an HTTP channel such as ntfy comes. No compile-time-checked SQL macros.
- Before finishing: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. Builds are capped at 4 parallel jobs in `.cargo/config.toml`.
