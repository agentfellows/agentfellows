# agentfellows-control-plane

The runtime of an agent system, as a library an application builds on. Part of AgentFellows, open-source agent infrastructure. Written for strangers.

## Objective

Hold the runtime every agent application needs, so an application keeps only what is its own: its words, its kinds of approval, its tools and its pages.

- **Moved in one part at a time,** each with its tests: the audit log first.
- **Hooks where an application differs:** a trait only where a caller must plug something in; names, settings and texts handed in, never written here.
- **The audit chain stays byte-exact:** `canonical` and `gojson` never change for an existing encoding version; a new encoding takes a new `v`.
- **Claim only what exists.** The README says what can be used today.

## Never mention other private projects

This repository will be public. It must never name, describe or link to the private applications that use it, or any other private project of the owner: not in code, comments, examples, tests, docs or commit messages. Examples use generic systems (a research desk, a support desk).

## Conventions

- `server/` is `fella-server` (crate `agentfellows-server`): `/v1` on axum, `openapi.json` the description every route must match, commands read by hand (`migrate`, `init NAME`, `serve`). Its tests run a real server on a free port.
- Rust, edition 2024, the library crate: `audit` (the hash chain), `gojson` (JSON and times as Go writes them), `time` (serde helpers for those times), `ledger` (spend per reply, read by company, group, agent and period), `guardrails` (a run's tool calls, agent-guard's history), `bluesky`, `web` and `github` (the outside services' clients; the application reads its settings and names itself), `secrets` (the secret stores, and `Sealed` for every program but the broker), `profiles` (provider profiles), `tiers` (compute tiers), `schema` (the server's `agent_runtime` tables, ADR 0001), `keys` (projects and API keys), `people` (people, invites, sessions), `org` (grades, roles, groups, members, the tree's rules), `agents` (agents' versioned settings, the tool catalog), `runs` (runs, holds, pre-flight, the kill switch, labels), `budgets` (spend limits on the project, a group, a member or a label per UTC day, week or month), `notices` (notices to people through agent-herald, each person `person:<id>` with a feed), `wakes` (agents woken through agent-shift: the gate is pre-flight, the executor asks for the run and follows it), `escalations` (stuck work stepped through a project's policy, RFC 0004), `events` (the event webhook: the audit chain delivered to the application's endpoint, signed, in order, from where it stopped, RFC 0005), `library` (the server's own tools: `escalation_answer` and the memory tools), `memory` (agents' memory through agent-lore: the pack at a session's start, the episode in a run's end, scopes `agent:`, `group:` and `project:`, labels the server sets, people's changes audited without text, daily tidying), `sessions` (a run's agent-workspace session, copied into the ledger), `gateway` (every tool call: the agent's tools, the schema, the guardrail policy, webhook tools signed with HMAC, connector actions through the broker), `connectors` (built-in connectors' manifests, connections: a connector set up under a name, the first named as it, keys `<project id>-<connection>-<secret>`, tools `<connection>.<verb>`, grants per run, limits per connection counting agents' and applications' calls together, an application's own calls of the actions a person allowed, the connectors `web`, `bluesky`, `github` and `models` (provider keys, handed by `fella-broker run` to one program), settings that say where a key is sent a person's alone, RFC 0002 and RFC 0009), `broker` (the server's client of `fella-broker`, the only program that reads keys, which renames keys set before connections once at its start), `proposals` (calls that wait for a person, decided only after their passkey signs the decision), `idempotency`, `error`. `client/` is `agentfellows-client`, the Rust client of `/v1`, written by hand, its tests keeping it to `openapi.json`. The server's `worker` starts and follows runs and revokes ended runs' grants, `mcp` is the gateway's MCP door for agents, and `broker` with `src/bin/fella-broker.rs` is the broker; its tests use `tests/common`, a fake agent-workspace. It uses agent-guard, agent-coffer, agent-herald, agent-shift, agent-lore and agent-workspace's SDK (`vendor/agent-workspace`) as any application would, through its public API.
- The application owns its tables and their migrations; the README gives each table this crate expects.
- Tests: `docker compose up -d --wait`, then `cargo test -p agentfellows-control-plane`. Each test makes a database of its own and installs `tests/schema.sql`.
- Designs in `docs/rfcs/` (RFC 0001: the server, its model and its API), decisions in `docs/decisions/` once made.
- Commit scope: `control-plane`.
- License: Apache 2.0.
