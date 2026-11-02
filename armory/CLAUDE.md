# agent-armory

Connectors as data: a Rust library a trusted program links to run any connector action a manifest file describes, the key borrowed for one call and placed only where the service's provider says. Open-source infrastructure, written for strangers.

## Objective

Be how agent systems add a service without writing code, and without an agent ever holding a key.

- **Manifests are data.** A connector is a TOML file checked against the format. New behaviour comes from the format, extended rarely and each time with tests, never from code per service.
- **The rules hold whatever a manifest says.** Listed hosts, HTTPS, a key only where the provider says, paths encoded segment by segment, answers cut and bounded. A change that loosens one needs an RFC.
- **No key is kept.** The engine borrows a key for one call; it keeps none and logs none.
- **Every manifest has recordings,** and the catalogue's run in its tests.
- **Claim only what exists.** The README says what can be used today.

## Never mention other private projects

This repository will be public. It must never name, describe or link to the private application that first uses it, or any other private project of the owner: not in code, comments, examples, tests, docs or commit messages. Examples use generic agents and services (a news desk, a support desk, a researcher).

## Conventions

- Rust, edition 2024, one crate. `cargo test -p agent-armory` needs nothing else running.
- Its design is RFC 0013 in `../control-plane/docs/rfcs/`; its own ADRs, when it has any, go in `docs/decisions/`.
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
