# agent-guard

Deterministic guardrails for AI agents' tool calls: a Rust library where an application describes rules as data, keeps what an agent's run has called and been given, and asks before each new call whether it may run. Open-source infrastructure, written for strangers.

## Objective

Be the layer people building agent systems reach for when a prompt saying "don't" is not enough.

- **Deterministic** (ADR 0002). Every rule is decided by the call's arguments and the run's own history. No model, no network, no clock: the same call gets the same answer.
- **Rules are data.** A policy is JSON the application can store, show and change. New behaviour comes from new rule kinds, added rarely and each with tests, never from code per application.
- **No application concepts.** A run is whatever the application passes as history. agent-guard keeps no state.
- **Claim only what exists.** The README says what can be used today.

## Never mention other private projects

This repository will be public. It must never name, describe or link to the private application that first uses it, or any other private project of the owner: not in code, comments, examples, tests, docs or commit messages. Examples use generic agents (a news desk, a support desk, a researcher).

## Conventions

- Record decisions in `docs/decisions/` as ADRs (immutable once accepted; supersede instead). Update the index table.
- Rust, edition 2024, one crate. `cargo test` needs nothing else running.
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

- Idiomatic Rust, kept plain: `Result` and `?`, enums with `match`, `Option`, iterators, derives, the standard traits. No generic abstractions, trait hierarchies or macros of our own until a second real use needs them.
- Explicit types at public boundaries. Small modules. No `unsafe`.
- Comments say why, and explain a construct a newcomer may not know the first time a file uses it.
- Few dependencies with minimal features: `serde`, `serde_json`, `regex`.
- Before finishing: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. Builds are capped at 4 parallel jobs in `.cargo/config.toml`.
