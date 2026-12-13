# ADR 0005: fella is AgentFellows' command line; its supervisor stays parts as data

- **Status:** Accepted
- **Date:** 2026-12-13

## Context

ADR 0002 made fella a supervisor that knows nothing about any one application: `up`, `down`, `restart`, `status`, `logs` and `check` read `fella.toml` and run its parts, whatever they are. `fella init` (RFC 0004) already knows one system: it finds `fella-server`, chooses its ports and writes a `fella.toml` and an `app.env` for AgentFellows' parts.

People who run AgentFellows also need to change what the system holds, such as its skills and the plugins that bring them (control-plane RFC 0064). Today that takes an application written with an SDK, or the console in a browser. Command-line tools of other products, such as `gh`, `docker` and `claude`, do both jobs: they run things and they talk to the product's API, from one program people install once.

The server's API has a Rust client in this repository, `agentfellows-client`, released with the server and tested against it, with a method for each `/v1` operation.

## Decision

We will make fella AgentFellows' command line, in two kinds of command.

- **The system's commands** stay as ADR 0002 says: `up`, `down`, `restart`, `status`, `logs` and `check` read `fella.toml` and know nothing about any one application. `init` and `update` keep their own records.
- **Commands for what the system holds,** starting with `fella skills` and `fella plugins`, call the server's `/v1` through `agentfellows-client`, as any application does. They never read the server's database or files.

These commands find the server in the system's folder, the folder of `fella.toml` as `-c`, `FELLA_CONFIG` or the current folder name it: `FELLA_URL` and `FELLA_KEY_FILE` in its `app.env`, as `fella init` writes them. `FELLA_URL` and `FELLA_KEY` in the environment take their place, for a server on another machine. Each such command has `--json`, so a script, CI or a coding agent can read its answer. A command that changes the system shows what it will change and asks before it does; with `--yes` it does so only when it also names exactly what was shown, such as a plugin plan's fingerprint.

## Consequences

- People install one program to run a system and to change what it holds, and the commands work after `fella init` and `fella up` with nothing more to set.
- fella depends on `agentfellows-client`, and through it on reqwest, which the workspace already uses. A fella and a server of the same release always agree, since they are released together; a fella older than the server may lack a command.
- The supervisor's code does not change, and a `fella.toml` for another system still runs.
- Each later group of commands, such as `fella agents` or `fella runs`, is added when a real need asks for it, on the same rules.
