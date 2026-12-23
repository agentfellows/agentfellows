# fella

Run an agent system's processes on one machine: started in order, ready-checked, kept running, started at login, stopped cleanly. The command-line tool of AgentFellows, the open-source backend for agent apps. Written for strangers.

## Objective

Be the one command a person runs to bring a self-hosted agent system up, instead of a terminal per program and a list of steps.

- **Processes are data** (ADR 0002): one `fella.toml` lists the programs, their order and their readiness checks; fella knows nothing about any one application.
- **Every process runs in the foreground under one supervisor** (ADR 0002): no daemons that detach, so fella always knows each one's operating-system process and can stop it.
- **The operating system keeps the supervisor alive** (ADR 0003): a launchd agent on macOS; the supervisor keeps the processes alive.
- **Claim only what exists.** The README says what can be used today.

## Never mention other private projects

This repository will be public. It must never name, describe or link to the private applications that use it, or any other private project of the owner: not in code, comments, examples, tests, docs or commit messages. Examples use generic systems (a research desk, a support desk).

## Conventions

- Record decisions in `docs/decisions/` as ADRs (immutable once accepted; supersede instead), and designs still being decided in `docs/rfcs/`. Update the index tables.
- Rust, edition 2024, one crate, one program, `src/main.rs`: `config` (the system file, `fella.toml`, with its `[[process]]` entries), `init` (`fella init`, RFC 0004), `ready` (readiness checks), `supervise` (the supervisor), `status` (the status file), `launchd` (starting at login on macOS), `logs` (following a log), `update` (`fella update`, RFC 0002), `places` (where status and logs live), and for what the system holds (ADR 0005, control-plane RFC 0064): `server` (the server from `app.env` or `FELLA_URL` and `FELLA_KEY`), `args` (their words and options), `ask` (asking before a change, columns), `agents` (`fella agents add`, an agent from its file), `skills` (`fella skills`), `plugins` (`fella plugins`); and `connectors` (`fella connectors draft` and `stand-in`, with armory's library and no server, control-plane RFC 0059; `add`, `update`, `list` and `show`, the project's own connectors through the server, RFC 0070). Arguments are read by hand.
- Tests: `cargo test`. `tests/supervise.rs` runs the supervisor on real processes, `tests/update.rs` an update and a rollback, `tests/output.rs` output into a closed pipe, `tests/invite.rs` `fella invite` with a stand-in `fella-server`; `FELLA_TEST_FAST` shortens the pauses between restarts, `FELLA_HOME` keeps status and logs in the test's folder.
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
- Explicit types at public boundaries. Small modules. No `unsafe`: signals go to process groups through the `kill` program.
- Comments say why, and explain a construct a newcomer may not know the first time a file uses it.
- Few dependencies with minimal features: `tokio`, `serde`, `serde_json`, `toml`, `agentfellows-client` for the server's API, and `agent-armory` for drafting connectors.
- Before finishing: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. Builds are capped at 4 parallel jobs in `.cargo/config.toml`.
