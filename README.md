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

AgentFellows is one server with one API, `/v1`, for applications that run AI agents. Your app sends a task. The server runs the agent in a sandbox, with the harness and the model you choose, and handles everything around it: keys, approvals, budgets, memory, files and an audit log.

![How an agent runs: your app calls the SDK, the server runs the agent's harness in a sandbox with no keys inside, and the broker adds the model's key on the way out](docs/assets/how-it-runs.png)

## Why

An agent that acts needs your keys, your tools and your data. Each team that gives an agent these builds the same parts by hand: a sandbox, a place for the keys, a way for a person to say yes, and a record of what happened. AgentFellows is those parts, as one server you run yourself.

- **Keys never enter a sandbox.** The broker holds them and adds them to each call on the way out.
- **A person decides.** A tool call that needs approval waits for a person, who decides with a passkey.
- **Every step is on record.** The audit log is a hash chain anyone can verify.
- **Your choice of harness and model.** Claude Code, OpenCode or pi; Anthropic, DeepSeek, Ollama, or any API compatible with Anthropic's Messages API.
- **Yours to run.** A laptop, your servers, Docker Compose or Kubernetes. Apache 2.0.

## Security

Agents run code they wrote and read pages they found. Each layer assumes the agent may be wrong, and keeps your keys and systems out of its reach.

| | |
|---|---|
| **Credential injection** | The agent calls the model with a session token. Its edge adds a secret only it holds, the gateway checks both with the budget and expiry, and only then injects the real key on the way out. A token copied out of a sandbox opens nothing. |
| **A sandbox per run** | Every run starts in a fresh sandbox. On Linux, each gets a kernel of its own with Kata or gVisor; on a Mac, Apple's containers. |
| **Network allow-list** | A sandbox reaches only its edge. The edge lets through the hosts you list, and refuses private addresses and the cloud's metadata service. |
| **Own your key store** | Keys stay where you keep them: a file, the macOS Keychain or Google Cloud Secret Manager. Only the broker reads them. |
| **One-use grants** | For GitHub, Stripe or your own services, an agent gets a short grant for one tool. The tool redeems it outside the agent, and every use is counted. |
| **Passkey approvals** | A tool call that needs approval waits for a person, who decides it with a passkey, and policy is checked on every call. |
| **Verifiable audit log** | Every change, by a key, an agent, a person or the server, in a hash chain anyone can verify. |

On hosts the server starts on demand, the real key never reaches the host machine: the server adds it through its relay. The guide's [security page](docs/guide/src/security.md) has the details, and [SECURITY.md](SECURITY.md) says how to report a vulnerability.

## Quickstart

You need Docker running, and a model: [Ollama](https://ollama.com) with `ollama pull qwen2.5:7b`, or an API key.

**1. Install `fella`.** Download the package for your machine from the [latest release](https://github.com/agentfellows/agentfellows/releases/latest): Apple silicon Macs, or Linux on x86-64 and arm64.

```sh
curl -LO https://github.com/agentfellows/agentfellows/releases/download/v0.3.0/fella-v0.3.0-aarch64-apple-darwin.tar.gz
tar -xzf fella-v0.3.0-aarch64-apple-darwin.tar.gz
export PATH="$PWD/fella-v0.3.0-aarch64-apple-darwin:$PATH"
```

**2. Make a system and start it.**

```sh
fella init ~/my-desk
fella up --foreground -c ~/my-desk/fella.toml
```

`~/my-desk/app.env` holds the server's address, `FELLA_URL`, and the file with your application's key, `FELLA_KEY_FILE`.

**3. Ask an agent,** from TypeScript or Python:

```ts
import { readFileSync } from "node:fs";
import { createClient, orThrow } from "@agentfellows/sdk";

const key = readFileSync(process.env.FELLA_KEY_FILE!, "utf8").trim();
const fella = createClient({ baseUrl: process.env.FELLA_URL!, key });
const run = await orThrow(
  fella.POST("/v1/runs", { body: { agent_id: agentId, task: "What is a message queue?" } }),
);
```

```python
import os
from pathlib import Path
from agentfellows import Client

key = Path(os.environ["FELLA_KEY_FILE"]).read_text().strip()
af = Client(base_url=os.environ["FELLA_URL"], key=key)
run = af.request_run(agent_id=agent_id, task="What is a message queue?")
```

The [quickstart](docs/guide/src/quickstart.md) has every step, an API provider instead of Ollama, and [`examples/hello`](examples/hello/), the whole application in both languages.

## Features

| | |
|---|---|
| **Execution** | Sandboxed agents on your model and your harness. Durable runs, started by webhooks, events, schedules, timers and signals, with waits that survive restarts. Runs side by side, within limits per agent, per model and per machine. |
| **Control** | Credential isolation. Approvals decided with a passkey. Budgets by project, group, agent or label. An audit log anyone can verify. Scoped API keys and passkeys. |
| **Context** | Tools from connectors, MCP servers, programs and your own webhooks. Skills kept as versions, and plugins installed from Tuff packs by a plan a person reads. Memory a person can read and correct. Files agents and people share. |
| **People** | Rooms where people and agents talk, and briefs a team of agents carries to one proposal. Notifications and escalations to the people agents work for. People and teams. A console to watch, approve and steer your agents. |
| **Running it** | `fella` on one machine, Docker Compose, a Helm chart, sandbox hosts apart from the server, and hosts started on demand on Hetzner Cloud. |

Connections in the catalogue: GitHub, Linear, Notion, Asana, Sentry, Slack, Intercom, HubSpot, Gmail, SendGrid, Google Drive and Sheets, Bluesky, ElevenLabs, fal and web search. Missing one? A project adds any service from its OpenAPI description as [its own](docs/guide/src/own-services.md), or through an MCP server, and you can [request it for the catalogue](https://github.com/agentfellows/agentfellows/issues/new?template=service-request.yml).

Each feature and its part of the API: [docs/features.md](docs/features.md). The guide: [`docs/guide/`](docs/guide/src/SUMMARY.md), or `mdbook serve docs/guide`.

## SDKs

| Language | Package | Install |
|---|---|---|
| TypeScript | [`@agentfellows/sdk`](sdk/) | `npm install ./agentfellows-sdk-0.3.0.tgz`, from the release |
| Python | [`agentfellows`](sdk-python/) | `pip install ./agentfellows-0.3.0-py3-none-any.whl`, from the release |

Both are generated from the server's [OpenAPI description](control-plane/server/openapi.json). [`examples/`](examples/) holds applications built on them: [`news-desk`](examples/news-desk/) drafts posts a person approves before they are published, and [`support-desk`](examples/support-desk/) proposes refunds a person approves before they are paid.

## How it is built

One repository, a product in each folder, each usable on its own:

| Folder | Product | What it is |
|---|---|---|
| [`control-plane/`](control-plane/) | agentfellows-control-plane | The runtime, as a library, and `fella-server` and `fella-broker`. |
| [`fella/`](fella/) | fella | The command line: runs a system's parts on one machine, and updates them. |
| [`shift/`](shift/) | agent-shift | Durable shifts: events turned into agent runs, on your Postgres. |
| [`post/`](post/) | agent-post | A durable mailbox: addresses, inboxes, and messages that are never lost. |
| [`coffer/`](coffer/) | agent-coffer | Credentials agents never hold: every use a short grant, redeemed outside the agent. |
| [`guard/`](guard/) | agent-guard | Guardrails for tool calls: rules as data, checked against the run's own history. |
| [`armory/`](armory/) | agent-armory | Connectors as data: a manifest per service, run by one engine that keeps the keys. |
| [`lore/`](lore/) | agent-lore | Memory: short records kept between runs, recalled by search. |
| [`fs/`](fs/) | agent-fs | Files: MCP file tools over any place files are kept; the program `fella-fs`. |
| [`herald/`](herald/) | agent-herald | Notices to the people agents work for, told once and never lost. |
| [`sdk/`](sdk/), [`sdk-python/`](sdk-python/) | SDKs | Typed clients for `/v1`. |

Sandboxes are run by [agent-workspace](https://github.com/agentfellows/agent-workspace), a repository of its own; [`vendor/agent-workspace`](vendor/agent-workspace/) is a copy of its Rust SDK, refreshed with `scripts/vendor-agent-workspace.sh`.

## Building from source

One Cargo workspace for every product. Name the product's crate:

```sh
cargo build -p fella -p agentfellows-server
cargo test -p agent-guard
```

The SDKs use pnpm (`sdk/`) and uv (`sdk-python/`), and each README says how to build and test them. The libraries' tests need Postgres: each folder's `compose.yaml` starts it with `docker compose up -d --wait`. [docs/releasing.md](docs/releasing.md) says how a release is made, and [ADR 0001](docs/decisions/0001-schemas-only-add.md) records how schemas change.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) says how to build, test and send a change. Report a vulnerability privately, as [SECURITY.md](SECURITY.md) says.

## License

Apache 2.0, every product. See [LICENSE](LICENSE).
