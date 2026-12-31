# agent-fs

Files for AI agents: one set of MCP file tools (`tools`) over any place files are kept (`Backend`), a folder first (`Local`), served over standard input and output by the program `fella-fs`. Open-source infrastructure, written for strangers.

## Objective

Be the files server an agent system can give an agent without worrying where the files are or what else it might reach.

- **One set of tools, many places.** A new place is a new `Backend`; the tools never change for it.
- **Inside the place, always.** `Rel` never names anything outside; a backend refuses a path that leads outside, links included.
- **Reading unless told.** Without `--change`, no tool that changes files is listed or done.
- **No deleting.** No tool deletes (`Backend::remove` is for the program that uses the library, never for a tool); replacing, editing and moving say they are destructive.
- **Claim only what exists.** The README says what can be used today.

## Never mention other private projects

This repository will be public. It must never name, describe or link to the private application that first uses it, or any other private project of the owner: not in code, comments, examples, tests, docs or commit messages. Examples use generic agents and folders.

## Conventions

- Designs in `docs/rfcs/`, with the index table kept up to date.
- Rust, edition 2024, one crate with one program. `cargo test -p agent-fs` needs nothing else running; the sandbox test runs on macOS only.
- License: Apache 2.0.
- Commit messages: Conventional Commits with the scope `fs`, as the repository's `CLAUDE.md` says.
