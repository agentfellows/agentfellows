# Features

AgentFellows is one server with one API, `/v1`, and each thing it does for an application is a feature. This page lists them, what each is for, and which product in this repository builds it.

Every operation in the server's description, [`openapi.json`](../control-plane/server/openapi.json), carries exactly one tag, and the tag is its feature. An API reference generated from the description is grouped by feature, in the four groups below and the project (`x-tagGroups`), and the [SDK](../sdk/) reaches each operation by its path. A test fails when an operation has no feature or more than one, or a feature is in no group.

## Execution

| Feature | Tag | What it does | Built by |
|---|---|---|---|
| Sandboxed agents | `agents` | Define an agent once, with its model, harness, tools and budget, and run it in a fresh sandbox each time, with every event of the run to read or stream. An agent hands pieces of its task to subagents, each a run of its own under every limit. | [agent-workspace](https://github.com/agentfellows/agent-workspace), the server |
| Durable runs | `durable-runs` | Turn a webhook, a service's event, a schedule, a set time, a signal or a person's answer into a run; bursts merge into one run, and every wait survives restarts. | [agent-shift](../shift/) |
| Concurrent runs | `concurrent-runs` | Run an agent's pieces of work side by side, each on its own lane, held to limits per agent, per model, per project and per machine, the most urgent first. | [agent-shift](../shift/) |

## Control

| Feature | Tag | What it does | Built by |
|---|---|---|---|
| Credential isolation | `keys` | People give keys and sign in to services once; agents use them through short grants and never see them. | [agent-coffer](../coffer/), the key broker |
| Approvals | `approvals` | Actions that matter wait for a person to approve them with a passkey; the policy is checked on every tool call. | [agent-guard](../guard/) |
| Budgets | `budgets` | A spending limit for the project, a group, an agent or a label, by day, week or month, checked before every run starts, with spend counted from the ledger. | the server |
| Audit log | `audit` | Every change, by a key, an agent, a person or the server, in a hash chain anyone can verify, with your application's own events beside them. | [the control plane](../control-plane/) |
| Access control | `access-control` | Every API key carries only the scopes it needs, and its secret is shown once; people sign in with passkeys or recovery codes, and every session can be revoked. | the server |

## Context

| Feature | Tag | What it does | Built by |
|---|---|---|---|
| Tools and MCP | `tools` | Give agents services' actions as tools, from connectors described as data, any remote MCP server, a program on the machine, or your own webhooks. | [agent-armory](../armory/) |
| Skills and plugins | `agents` | Give agents skills from a library where every save is a version, and install plugins from Tuff packs by a plan a person reads, with a scan of their files and trust decided apart. | the server, [Tuff](https://github.com/kannandreams/tuff) |
| Memory | `memory` | Agents remember between runs, as records and notes a person can read, correct, share and take out. | [agent-lore](../lore/) |
| Files | `files` | Folders agents and people share, with versions, moves and who may see what. | [agent-fs](../fs/) |

## Collaboration

| Feature | Tag | What it does | Built by |
|---|---|---|---|
| Rooms and briefs | `rooms-and-briefs` | Rooms where people and agents talk, and briefs a team of agents carries to one proposal. | [agent-post](../post/) |
| Notifications | `notifications` | Notifications on each person's feed, and stuck work escalated step by step to whoever can move it. | [agent-herald](../herald/) |
| People and teams | `people` | People and agents in one organisation: grades, roles and groups give each their place and their reporting lines. | the server |

## Your project

Around the features, the tag `project` holds what every application needs: its settings as one document, health and metrics. The tag `internal` marks the one route agents call from inside their sandbox, their door to their tools; applications never call it.

## How the parts are named

The command is `fella`: it installs and runs everything on one machine. The running parts are named for what they do: the AgentFellows server answers `/v1`, and the key broker is the only program that reads a key. The products in this repository's folders are how the features are built; use one alone when you need only that part, such as agent-shift as a Rust library.
