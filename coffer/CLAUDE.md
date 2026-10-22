# agent-coffer

Credentials for AI agents that never hold them: a Rust library where a secret stays in a store, a run of an agent gets a short grant to use it through one tool, the tool redeems the grant outside the agent at the moment it acts, and every use is counted and revocable. Grants live on the application's own Postgres. Open-source infrastructure, written for strangers.

## Objective

Be the layer people building agent systems reach for instead of putting API keys in an agent's environment.

- **A broker, not a vault** (ADR 0002). Stores hold secrets at rest behind the `Store` trait; the broker never writes a secret. A store whose access list names the writer, the Keychain, can put one for the application (ADR 0005).
- **No application concepts.** A holder is an opaque identifier chosen by the application. agent-coffer does not know what a run, an agent or an approval is.
- **A library first,** on the application's database.
- **Never leak a value.** No error, `Debug` output or log line may contain a secret's value. Tests check this.
- **Claim only what exists.** The README says what can be used today.

## Never mention other private projects

This repository will be public. It must never name, describe or link to the private application that first uses it, or any other private project of the owner: not in code, comments, examples, tests, docs or commit messages. Examples use generic agents (a support desk, a researcher, a report writer).

## Conventions

- Record decisions in `docs/decisions/` as ADRs (immutable once accepted; supersede instead). Update the index table.
- Rust, edition 2024, one crate. Tests: `docker compose up -d --wait` starts Postgres on 127.0.0.1:5436; `cargo test --all-features` (the Google store is behind the `google` feature; the Keychain store, behind `keychain`, is tested on macOS against the login Keychain, under services of its own). Each test makes a database of its own.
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
- Few dependencies with minimal features: `tokio`, `tokio-postgres`, `deadpool-postgres`; with the `google` feature, `reqwest` (rustls), `serde` and `serde_json`; with `keychain` on macOS, `security-framework`. No compile-time-checked SQL macros.
- Before finishing: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. Builds are capped at 4 parallel jobs in `.cargo/config.toml`.
