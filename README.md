<p align="center">
  <img src="docs/assets/logo.svg" width="64" height="64" alt="AgentFellows">
</p>

<h1 align="center">AgentFellows</h1>

<p align="center">
  <b>The open-source backend for agent apps.</b><br>
  Run your choice of agent harness with isolated execution, durable state, memory and governance through a single API. On your own infrastructure.<br>
  Open source · Apache 2.0 · Self-hosted
</p>

<p align="center">
  <a href="https://github.com/agentfellows/agentfellows/releases/latest"><img src="https://img.shields.io/github/v/release/agentfellows/agentfellows?color=C6F432&labelColor=09080F" alt="Release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache%202.0-8B5CF6?labelColor=09080F" alt="License: Apache 2.0"></a>
  <a href="https://github.com/agentfellows/agentfellows/actions/workflows/control-plane.yml"><img src="https://github.com/agentfellows/agentfellows/actions/workflows/control-plane.yml/badge.svg" alt="Server tests"></a>
  <a href="https://github.com/agentfellows/agentfellows/actions/workflows/sdk.yml"><img src="https://github.com/agentfellows/agentfellows/actions/workflows/sdk.yml/badge.svg" alt="SDK tests"></a>
  <a href="https://agentfellows.dev"><img src="https://img.shields.io/badge/docs-agentfellows.dev-C6F432?labelColor=09080F" alt="Docs"></a>
</p>

---

AgentFellows is an open-source backend for applications that run AI agents. Your application starts agent runs through one API, and AgentFellows runs each agent in its harness inside a sandbox, keeps its state and memory, and enforces approvals, budgets and an audit log.

![How an agent runs: your app calls the SDK, the server runs the agent's harness in a sandbox with no keys inside, and the broker adds the model's key on the way out](docs/assets/how-it-runs.png)

- **Harness-native.** Agents run in Claude Code, OpenCode, Kodelet or pi, with the harness's own tools and skills.
- **Any model.** Anthropic's models, any compatible API, open models through Ollama, and Apple's on-device models on a Mac.
- **Keyless sandboxes.** No real key enters a sandbox. The gateway adds keys to calls on the way out.
- **Passkey approvals.** A call that needs approval waits for a person to sign it with a passkey.
- **Verifiable audit log.** Every change is kept in a hash chain anyone can verify.
- **Run it anywhere.** Your laptop, your servers or Kubernetes, or a server in your own cloud account.

## Install

```sh
brew install agentfellows/tap/fella
```

Or download the package for an Apple silicon Mac, or Linux on x86-64 or arm64, from the [latest release](https://github.com/agentfellows/agentfellows/releases/latest).

## Start

You need Docker running, and a model: [Ollama](https://ollama.com) or an API key.

```sh
fella init ~/my-desk
fella up --foreground -c ~/my-desk/fella.toml
```

Then ask an agent from your application:

```python
import os
from pathlib import Path
from agentfellows import Client

key = Path(os.environ["FELLA_KEY_FILE"]).read_text().strip()
af = Client(base_url=os.environ["FELLA_URL"], key=key)
run = af.request_run(agent_id=agent_id, task="What is a message queue?")
```

`~/my-desk/app.env` holds `FELLA_URL` and `FELLA_KEY_FILE`. The [quickstart](https://agentfellows.dev/docs/quickstart) has every step, in TypeScript and Python.

## Documentation

Everything else is at **[agentfellows.dev/docs](https://agentfellows.dev/docs/introduction)**: concepts, the guide to each feature, running on a server, security and the API. The same pages are in [`docs/guide/`](docs/guide/src/SUMMARY.md).

| SDK | Package |
|---|---|
| TypeScript | [`@agentfellows/sdk`](sdk/) |
| Python | [`agentfellows`](sdk-python/) |
| Rust | [`agentfellows-client`](control-plane/client/) |
| Any HTTP client | [`openapi.json`](control-plane/server/openapi.json) |

[`examples/`](examples/) holds applications built on them.

## What's inside

AgentFellows is one server built from parts. Each part is a folder here with its own README, and each can be used on its own.

| Folder | What it does |
|---|---|
| [`control-plane/`](control-plane/) | **The server and its API,** `/v1`, with the console built in. Runs agents and keeps approvals, budgets and the audit log. |
| [`fella/`](fella/) | **The command line.** Starts every part on your machine, keeps it running and updates it. |
| [`coffer/`](coffer/) | **Credential broker.** Keys stay in your key store. An agent gets a one-use grant for one tool, redeemed outside the sandbox. |
| [`guard/`](guard/) | **Guardrails.** Controls what agents can execute: each tool call is checked against your rules before it runs. |
| [`shift/`](shift/) | **Durable runs.** Webhooks, schedules and timers start runs that survive restarts. |
| [`lore/`](lore/) | **Memory.** What an agent remembers between runs, with how far to trust it. |
| [`armory/`](armory/) | **Connections.** Services such as GitHub, Slack and Linear, each described as data. |
| [`fs/`](fs/) | **Files.** File tools for agents over a folder or a bucket. |
| [`herald/`](herald/) | **Notifications** to the people agents work for. |
| [`post/`](post/) | **Rooms and briefs.** People and agents talk in rooms, and a lead agent and its team work one request together. |
| [`sdk/`](sdk/), [`sdk-python/`](sdk-python/) | **The SDKs** for TypeScript and Python. |
| [`examples/`](examples/) | Applications built on the SDKs. |

Sandboxes are run by [Agent Workspace](https://github.com/agentfellows/agent-workspace), a repository of its own.

## Contributing

Each folder is a product with its own README. [CONTRIBUTING.md](CONTRIBUTING.md) says how to build, test and send a change, and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) applies to everyone taking part. Report a vulnerability privately, as [SECURITY.md](SECURITY.md) says.

## License

Apache 2.0. See [LICENSING.md](LICENSING.md).
