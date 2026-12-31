# RFC 0004: A new system

**Status:** Proposed and built, 2026-12-04. The install of the repository's [RFC 0001](../../../docs/rfcs/0001-a-first-release.md), step 3.

## Summary

`fella init DIR` makes a new AgentFellows system in a folder: the parts file, the database, the settings and the keys. `fella up` then runs it. Before this, a stranger had to copy an example's parts file and change it by hand.

## The design

- **It only writes files.** Nothing starts and nothing outside the folder changes. The supervisor still knows nothing about the parts it runs (ADR 0002): the parts file is text that `init` writes.
- **Everything the system keeps is in the folder,** the broker's socket and keys too, but for the database's Docker volume. Its ports are free ones when it is made. A second system on the machine is never touched.
- **Keys are made at random,** in files only their owner reads, one for each part: a part holds no key it does not need. Only `migrate` enters the database as its owner; the server and the broker use a role with fewer rights. An application is given `app.env`, which names its API key's file and holds no key itself.
- **The folder is in the current one** (2026-12-30). `fella init` alone asks where, and offers `my-desk` in the folder the person is in; without a terminal it takes that. The first instructions named `~/my-desk`, which put systems in people's home folders.
- **Without Docker, by choice** (2026-12-30). When Docker cannot be used, `init` asks; `--local` asks for it directly. Postgres 18 comes from the machine's own packages, Homebrew's on a Mac, so its security fixes do too, and its data is in the system's folder. Agent-workspace keeps its Docker sandbox setting: a coding agent's run fails without Docker, and is never run unprotected on the person's machine.
- **A folder that has a system is refused:** its keys open a database already made.
- **The programs** are those beside `fella`, or on the `PATH`; `--aw` names agent-workspace's.
- **Two questions, the folder and an API key** (2026-12-31). A new person is up without a download of several gigabytes, so the default model is a provider's. An Anthropic key is known by its start; for any other, the provider's address and model are asked too. The key goes in the system's own store, the Keychain or the desktop's keyring, where the system file names it under `secrets`, and never into a file: where there is no store, it is an environment variable the person sets. It is reached with the system's own program, `security` or `secret-tool`: macOS would ask again about each new build of `fella`, for a system that starts with nobody there. So the store keeps the key out of files, backups and commits, and not from other programs the person runs; the sandbox of MCP programs denies them the Keychain. `fella key` changes it. Everything else is a flag or a page of the guide; a local model is `--model qwen2.5:7b`. Without a terminal nothing is asked, and a line in the key's place shows where it goes.
- **One flow to an open console** (2026-12-31). For a person at a terminal, the installer goes on to `init`, and `init` to `up`, an invite for them and their browser. A key is tried with its provider first, by a call for one word. Without a terminal, or with `--no-start`, `init` only writes files, as at first.
- **The default model was `qwen2.5:7b`** until then. `qwen3.5:9b` sometimes spends its whole reply thinking and answers nothing. It is the better one for agents with tools.

## Not in this RFC

- **A person's first passkey.** It needs a page to make it on, and the server has none. An application serves it, as `examples/news-desk` does.
- **Installing without building,** which waits for a release.
