<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo.svg">
    <img src="docs/assets/logo-light.svg" width="64" height="64" alt="AgentFellows">
  </picture>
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
curl -fsSL https://raw.githubusercontent.com/agentfellows/agentfellows/main/install.sh | sh
```

The script installs `fella` and the programs it runs into `~/.local/bin`, after checking the package's checksum. It works on an Apple silicon Mac and on Linux, x86-64 or arm64.

Or with Homebrew:

```sh
brew install agentfellows/tap/fella
```

Packages for each platform are also on the [releases page](https://github.com/agentfellows/agentfellows/releases/latest).

## Example: one agent answers a question

You need Docker running, and a model: a local model or an API key. The steps below use a local model, which `fella init` sets up by default. For an API key, follow the [quickstart](https://agentfellows.dev/docs/quickstart) instead.

**1. Make a system.** Pull the default model, then write a system's settings and keys to a folder:

```sh
ollama pull qwen2.5:7b
fella init ~/my-desk
```

The folder holds:

| File | What it is |
|---|---|
| `fella.toml` | The system: each process, the order it starts in and how `fella` knows it is ready. |
| `app.env` | What your application needs: the server's address, `FELLA_URL`, and the file with its key, `FELLA_KEY_FILE`. |
| `env/` | Each process's settings and passwords. |
| `compose.yaml` | The database, run in Docker. |

`fella.toml` looks like this, shortened. `fella init` writes each program's full path.

```toml
name = "my-desk"

[env]
FELLA_LISTEN = "127.0.0.1:7081"
FELLA_ORIGIN = "http://localhost:7081"

[[process]]
name = "postgres"
run = ["docker", "compose", "up"]
ready = "tcp://127.0.0.1:5441"

# The only program that reads keys to outside services.
[[process]]
name = "broker"
run = ["fella-broker", "serve"]
env_files = ["env/broker"]
after = ["migrate"]

# Runs the agents, on the model at the upstream address.
[[process]]
name = "agent-workspace"
run = ["aw", "serve", "--addr", "127.0.0.1:7181", "--upstream", "http://127.0.0.1:11434"]
ready = "http://127.0.0.1:7181/v1/health"

[[process]]
name = "server"
run = ["fella-server", "serve"]
env_files = ["env/server"]
after = ["project", "broker", "agent-workspace"]
ready = "http://127.0.0.1:7081/v1/health"
```

**2. Start it.** Every process starts in order, and Ctrl-C stops them all. The console is at http://127.0.0.1:7081.

```sh
fella up --foreground -c ~/my-desk/fella.toml
```

**3. Ask an agent.** In a second terminal, download the [`hello`](examples/hello/) example and run it with the Python SDK from PyPI:

```sh
curl -fsSLO https://raw.githubusercontent.com/agentfellows/agentfellows/main/examples/hello/hello.py
uv run --env-file ~/my-desk/app.env --with agentfellows hello.py "What is a message queue?"
```

Its core is one run, requested and read back:

```python
import os, time
from pathlib import Path
from agentfellows import Client

fella = Client(
    base_url=os.environ["FELLA_URL"],
    key=Path(os.environ["FELLA_KEY_FILE"]).read_text().strip(),
)
run = fella.request_run(agent_id=agent_id, task="What is a message queue?")
while run["status"] != "ended":
    time.sleep(0.5)
    run = fella.get_run(run["id"])
print(run["answer"])
```

`agent_id` is the agent the example makes the first time. [`hello.ts`](examples/hello/hello.ts) does the same in TypeScript, and the [quickstart](https://agentfellows.dev/docs/quickstart) runs both.

## Documentation

The documentation is at **[agentfellows.dev/docs](https://agentfellows.dev/docs/introduction)**:

- **[Quickstart](https://agentfellows.dev/docs/quickstart):** a first agent, with a local model or an API provider.
- **[Concepts](https://agentfellows.dev/docs/concepts):** projects, agents, runs, approvals and the rest.
- **[Guides](https://agentfellows.dev/docs/agents):** each feature, from durable runs and budgets to memory and tools.
- **[Running it](https://agentfellows.dev/docs/running):** on one machine, on a server or on Kubernetes.
- **[Security](https://agentfellows.dev/docs/security):** what AgentFellows protects, and what you look after.
- **[API reference](https://agentfellows.dev/docs/api):** every operation of `/v1`.

The same pages are in [`docs/guide/`](docs/guide/src/SUMMARY.md), to read offline or change with the code.

| SDK | Package | Install |
|---|---|---|
| TypeScript | [`@agentfellows/sdk`](sdk/) | `npm install @agentfellows/sdk` |
| Python | [`agentfellows`](sdk-python/) | `pip install agentfellows` |
| Rust | [`agentfellows-client`](control-plane/client/) | from this repository |
| Any HTTP client | [`openapi.json`](control-plane/server/openapi.json) | |

## Components

AgentFellows is one server built from components. Each is a folder in this repository with its own README, and each can be used on its own.

| Folder | What it does |
|---|---|
| [`control-plane/`](control-plane/) | **The server and its API,** `/v1`, with the console built in. Runs agents and keeps approvals, budgets and the audit log. |
| [`fella/`](fella/) | **The command line.** Starts every process on your machine, keeps it running and updates it. |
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

Each folder is a product with its own README. [CONTRIBUTING.md](CONTRIBUTING.md) says how to build, test and send a change, and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) applies to everyone taking process. Report a vulnerability privately, as [SECURITY.md](SECURITY.md) says.

## License

Apache 2.0. See [LICENSING.md](LICENSING.md).
