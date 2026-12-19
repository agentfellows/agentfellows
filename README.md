<p align="center">
  <img src="docs/assets/logo.svg" width="64" height="64" alt="AgentFellows">
</p>

<h1 align="center">AgentFellows</h1>

<p align="center">
  <b>Let agents do real work in your app, safely.</b><br>
  Agents run in a sandbox with no keys inside. A person approves what matters, and every step is on record. Open source, on your machines.
</p>

<p align="center">
  <a href="https://github.com/agentfellows/agentfellows/releases/latest"><img src="https://img.shields.io/github/v/release/agentfellows/agentfellows?color=C6F432&labelColor=09080F" alt="Release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache%202.0-8B5CF6?labelColor=09080F" alt="License: Apache 2.0"></a>
  <a href="https://github.com/agentfellows/agentfellows/actions/workflows/control-plane.yml"><img src="https://github.com/agentfellows/agentfellows/actions/workflows/control-plane.yml/badge.svg" alt="Server tests"></a>
  <a href="https://github.com/agentfellows/agentfellows/actions/workflows/sdk.yml"><img src="https://github.com/agentfellows/agentfellows/actions/workflows/sdk.yml/badge.svg" alt="SDK tests"></a>
  <a href="https://agentfellows.dev"><img src="https://img.shields.io/badge/docs-agentfellows.dev-C6F432?labelColor=09080F" alt="Docs"></a>
</p>

---

AgentFellows runs AI agents for your application. Your app sends a task through the API. The server runs the agent in a sandbox, with the harness and model you choose, and handles the keys, approvals, budgets, memory, files and audit log around it.

![How an agent runs: your app calls the SDK, the server runs the agent's harness in a sandbox with no keys inside, and the broker adds the model's key on the way out](docs/assets/how-it-runs.png)

- **Keys never enter a sandbox.** The broker adds them to each call on the way out.
- **A person approves what matters,** with a passkey.
- **Every step is on record,** in an audit log anyone can verify.
- **Your harness and model:** Claude Code, OpenCode or pi; Anthropic, DeepSeek, Ollama or any API compatible with Anthropic's Messages API.
- **Runs on your machines:** a laptop, Docker Compose or Kubernetes.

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

[`examples/`](examples/) holds applications built on them.

## What's inside

AgentFellows is one server built from parts. Each part is a folder here with its own README, and each can be used on its own.

| Folder | What it does |
|---|---|
| [`control-plane/`](control-plane/) | The server and the API, `/v1`. Runs agents, holds the approvals, budgets and audit log, and serves the console. |
| [`fella/`](fella/) | The command line. Starts a whole system on one machine and updates it. |
| [`coffer/`](coffer/) | Keys. Keeps them away from agents and gives an agent a short, one-use grant instead. |
| [`guard/`](guard/) | Guardrails. Checks each tool call against rules before it runs. |
| [`armory/`](armory/) | Connections to services such as GitHub, Slack and Linear, described as data. |
| [`shift/`](shift/) | Durable runs. Turns webhooks, schedules and timers into agent runs that survive restarts. |
| [`lore/`](lore/) | Memory. Short notes agents keep between runs, which a person can read and correct. |
| [`fs/`](fs/) | Files. File tools for agents over a folder or a bucket. |
| [`herald/`](herald/) | Notifications to the people agents work for. |
| [`post/`](post/) | Messages. Mailboxes that never lose a message, and rooms where people and agents talk. |
| [`sdk/`](sdk/), [`sdk-python/`](sdk-python/) | The TypeScript and Python clients of the API. |
| [`examples/`](examples/) | Applications built on the SDKs. |

Sandboxes are run by [agent-workspace](https://github.com/agentfellows/agent-workspace), a repository of its own.

## Contributing

Each folder is a product with its own README. [CONTRIBUTING.md](CONTRIBUTING.md) says how to build, test and send a change, and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) applies to everyone taking part. Report a vulnerability privately, as [SECURITY.md](SECURITY.md) says.

## License

Apache 2.0. See [LICENSE](LICENSE) and [LICENSING.md](LICENSING.md).
