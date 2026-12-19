# AgentFellows

The open-source backend for agent apps, one repository with a product in each folder: `shift/` (agent-shift), `post/` (agent-post), `coffer/` (agent-coffer), `fs/` (agent-fs, with the program `fella-fs`), `guard/` (agent-guard), `herald/` (agent-herald), `lore/` (agent-lore), `control-plane/` (agentfellows-control-plane, the runtime as a library, with `fella-server` and `fella-broker`; `console/` holds the pages `fella-server` serves, part of it), `fella/` (the command line) and `sdk/` (`@agentfellows/sdk`, the TypeScript client of `/v1`, its types generated from `openapi.json`; regenerate them with `pnpm generate` when it changes) and `sdk-python/` (`agentfellows`, the Python client of `/v1`, its methods and types generated from `openapi.json`; regenerate them with `uv run scripts/generate.py` when it changes). `examples/` holds applications built on them, each with its own README: `examples/news-desk/` (RFC 0003) uses the SDK alone, a Node process with no build step and one page; `examples/support-desk/` (RFC 0063) uses the Python SDK alone, a Starlette process and one page. Each folder has its own `CLAUDE.md`, with that product's objective and rules: read it before working there. Written for strangers.

## Products stay separate

- **Each product stands alone.** A product uses another only through its public API, as any application would, never its internals. Its own README, documents, tests and version.
- **Records are per product:** ADRs and RFCs in the product's `docs/`, numbered from 0001 in each. A decision for the whole repository goes in `docs/` at the root, when one is needed.
- **`vendor/agent-workspace`** is agent-workspace's Rust SDK, copied in by `scripts/vendor-agent-workspace.sh` while agent-workspace is its own repository. Never edit it here.
- **One workspace** at the root: one lock file, shared dependency versions in `[workspace.dependencies]`, one set of build profiles. A product's crates are named in the root `Cargo.toml`.
- **CI per product:** `.github/workflows/<folder>.yml` runs when that folder, the workspace or the workflow changes, and checks only that product's crates with `-p`.

## Never mention other private projects

This repository will be public. It must never name, describe or link to the private applications that use it, or any other private project of the owner: not in code, comments, examples, tests, docs or commit messages. Examples use generic systems (a research desk, a support desk).

## Commit messages

[Conventional Commits](https://www.conventionalcommits.org), checked by a `commit-msg` hook in `.githooks/`. Enable it once per clone: `git config core.hooksPath .githooks`.

- **Form:** `type(scope): description`. Types: `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`, `revert`, `style`. The scope is the product's folder (`shift`, `post`, `coffer`, `fs`, `guard`, `herald`, `lore`, `control-plane`, `fella`, `sdk-python`), optionally followed by the part: `fix(coffer/keychain): ...`. No scope for a change to the whole repository.
- **Description:** imperative, lowercase unless it starts with a name, no full stop, subject at most 72 characters. Name the governing record when there is one, with its product: `(shift RFC 0002)`.
- **Body,** after a blank line, wrapped at 72: why, and what the diff does not show.
- **One topic per commit,** and one product per commit unless the change is one across products; merge with rebase, not squash.
- **No attribution lines.** The hook refuses them.
- **Never name the private applications that use these products.** List them in `.git/forbidden-names`, a local file that is not committed, and the hook refuses any message that names them. CI's `names` check refuses any tracked file that names them, from the repository variable `FORBIDDEN_NAMES`, one a line.

## Idiomatic, plain Rust

The maintainer reads this code to learn Rust:

- Idiomatic Rust, kept plain: `Result` and `?`, enums with `match`, `Option`, iterators, derives, the standard traits. No generic abstractions, trait hierarchies or macros of our own until a second real use needs them.
- Explicit types at public boundaries. Small modules. No `unsafe`.
- Comments say why, and explain a construct a newcomer may not know the first time a file uses it.
- Few dependencies with minimal features, the same across products: `tokio`, `tokio-postgres`, `serde_json`.
- Before finishing, for the product changed: `cargo fmt`, `cargo clippy -p <crate> --all-targets -- -D warnings`, `cargo test -p <crate>`. Builds are capped at 4 parallel jobs in `.cargo/config.toml`.
