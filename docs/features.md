# Features

AgentFellows is one server with one API, `/v1`, and each thing it does for an application is a feature. This page lists them, what each is for, and which product in this repository builds it.

Every operation in the server's description, [`openapi.json`](../control-plane/server/openapi.json), carries exactly one tag, and the tag is its feature: an API reference generated from the description is grouped by feature, and the [SDK](../sdk/) reaches each operation by its path. A test fails when an operation has no feature, or more than one.

| Feature | Tag | What it does | Built by |
|---|---|---|---|
| Agents that run in a sandbox | `agents` | Define an agent once, with its model, harness, tools and budget, and run it in a fresh sandbox each time, with every event of the run to read or stream. | [agent-workspace](https://github.com/kannandreams/agent-workspace), the server |
| Wake agents on events, schedules and answers | `wakes` | Turn a webhook, a service's event, a schedule or a person's answer into a run; bursts merge into one run, and waits survive restarts. | [agent-shift](../shift/) |
| Many runs at once, within limits | `at-once` | Run an agent's pieces of work side by side, each on its own lane, held to limits per agent, per model, per project and per machine, the most urgent first. | [agent-shift](../shift/) |
| Keys agents never hold | `keys` | People give keys and sign in to services once; agents use them through short grants and never see them. | [agent-coffer](../coffer/), the key broker |
| Tools, connectors and MCP servers | `tools` | Give agents services' actions as tools, from connectors described as data, any remote MCP server, a program on the machine, or your own webhooks. | [agent-armory](../armory/) |
| A person approves what matters | `approvals` | Actions that matter wait as proposals a person decides with a passkey; policy, budgets and holds are checked on every call. | [agent-guard](../guard/) |
| Memory | `memory` | Agents remember between runs, as records and notes a person can read, correct, share and take out. | [agent-lore](../lore/) |
| Files | `files` | Folders agents and people share, with versions, moves and who may see what. | [agent-fs](../fs/) |
| Agents working together | `together` | Rooms where people and agents talk, and briefs a team of agents carries to one proposal. | [agent-post](../post/) |
| Telling people | `telling` | Notices on each person's feed, and stuck work escalated step by step to whoever can move it. | [agent-herald](../herald/) |
| People, roles and teams | `people` | People sign in with passkeys; grades, roles and groups give agents and people their place and their reporting lines. | the server |
| A log no one can rewrite | `audit` | Every change, by a key, an agent, a person or the server, in a hash chain anyone can verify, with your application's own events beside them. | [the control plane](../control-plane/) |

Around the features, the tag `project` holds what every application needs: its keys, its settings as one document, health and metrics. The tag `internal` marks the one route agents call from inside their sandbox, their door to their tools; applications never call it.

## How the parts are named

The command is `fella`: it installs and runs everything on one machine. The running parts are named for what they do: the AgentFellows server answers `/v1`, and the key broker is the only program that reads a key. The products in this repository's folders are how the features are built; use one alone when you need only that part, such as agent-shift as a Rust library.
