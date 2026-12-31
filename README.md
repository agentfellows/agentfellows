<p align="center">
  <img src="docs/assets/logo-tile.svg" width="80" height="80" alt="AgentFellows">
</p>

<h1 align="center">AgentFellows</h1>

<p align="center">
  <b>The open-source backend for AI agents.</b><br>
  Run your choice of agent harness with isolated execution, durable state, memory and governance through a single API. On your own infrastructure.<br>
  Open source · Apache 2.0 · Self-hosted
</p>

<p align="center">
  <a href="https://github.com/agentfellows/agentfellows/releases/latest"><img src="https://img.shields.io/github/v/release/agentfellows/agentfellows?color=22698F&labelColor=111111" alt="Release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache%202.0-666666?labelColor=111111" alt="License: Apache 2.0"></a>
  <a href="https://github.com/agentfellows/agentfellows/actions/workflows/control-plane.yml"><img src="https://github.com/agentfellows/agentfellows/actions/workflows/control-plane.yml/badge.svg" alt="Server tests"></a>
  <a href="https://github.com/agentfellows/agentfellows/actions/workflows/sdk.yml"><img src="https://github.com/agentfellows/agentfellows/actions/workflows/sdk.yml/badge.svg" alt="SDK tests"></a>
  <a href="https://agentfellows.dev"><img src="https://img.shields.io/badge/docs-agentfellows.dev-22698F?labelColor=111111" alt="Docs"></a>
</p>

<p align="center">
  <b>English</b> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a> ·
  <a href="README.zh-CN.md">简体中文</a>
</p>

---

AgentFellows is an open-source backend for applications that run AI agents. Your application starts agent runs through one API, and AgentFellows runs each agent in its harness inside a sandbox, keeps its state and memory, and enforces approvals, budgets and an audit log.

![How an agent runs: your app calls the SDK, the server runs the agent's harness in a sandbox with no keys inside, and the broker adds the model's key on the way out](docs/assets/how-it-runs.png)

- **Harness-native.** Agents run in OpenCode, pi, Kodelet or goose, with the harness's own tools and skills. Claude Code works too, when you install it yourself.
- **Any model.** Anthropic's models, any compatible API, open models through Ollama, and Apple's on-device models on a Mac.
- **Keyless sandboxes.** No real key ever enters a sandbox. The gateway adds keys to calls on the way out.
- **Passkey approvals.** A call that needs approval waits until a person signs it with a passkey.
- **Verifiable audit log.** Every change is recorded in a hash chain that anyone can verify.
- **Run it anywhere.** Your laptop, your servers or Kubernetes, or a server in your own cloud account.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/agentfellows/agentfellows/main/install.sh | sh
```

The script checks the package's checksum, then installs `fella` and the programs it runs into `~/.local/bin`. It works on an Apple silicon Mac and on Linux, x86-64 or arm64.

Or with Homebrew:

```sh
brew install agentfellows/tap/fella
```

You can also find packages for each platform on the [releases page](https://github.com/agentfellows/agentfellows/releases/latest).

## Try it: ask your first agent a question

You'll need an API key from a model provider, such as Anthropic, and Docker running if you want coding agents. If you have no Docker, `fella init` offers to run without it. To use a model on your own computer instead, see [Another model](https://agentfellows.dev/docs/quickstart#another-model).

**1. Make a system.** `fella init` takes you through it: a folder, a model from your provider, your API key, which it tries, and then it starts the system and opens the console in your browser. The installer above starts it for you the first time.

```sh
fella init
```

The folder contains:

| File&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp; | What it is |
|---|---|
| `fella.toml` | The system: each process, the order it starts in and how `fella` knows it's ready. |
| `app.env` | What your application needs: the server's address, `FELLA_URL`, and the file with its key, `FELLA_KEY_FILE`. |
| `env/` | Each process's settings and passwords. |
| `compose.yaml` | The database, run in Docker. A system without Docker doesn't have this file. |

Here is `fella.toml`, shortened. `fella init` writes each program's full path.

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
run = ["aw", "serve", "--addr", "127.0.0.1:7181", "--upstream", "https://api.anthropic.com"]
ready = "http://127.0.0.1:7181/v1/health"

[[process]]
name = "server"
run = ["fella-server", "serve"]
env_files = ["env/server"]
after = ["project", "broker", "agent-workspace"]
ready = "http://127.0.0.1:7081/v1/health"
```

**2. Start and stop it.** On a Mac, the system runs in the background, and `fella down` stops it. On Linux it runs in that terminal until Ctrl-C, and this starts it again:

```sh
cd my-desk
fella up --foreground
```

**3. Ask an agent.** In a second terminal, in the folder that holds `my-desk`, download the [`hello`](examples/hello/) example and run it with the Python SDK from PyPI:

```sh
curl -fsSLO https://raw.githubusercontent.com/agentfellows/agentfellows/main/examples/hello/hello.py
uv run --env-file my-desk/app.env --with agentfellows hello.py "What is a message queue?"
```

At its core the example requests one run and reads the answer back:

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

`agent_id` is the agent the example creates the first time it runs. [`hello.ts`](examples/hello/hello.ts) does the same in TypeScript, and the [quickstart](https://agentfellows.dev/docs/quickstart) covers both.

## Build with a coding agent

Claude Code can write your agent app for you. Install the `agentfellows` plugin in Claude Code, then ask for an app with `/agentfellows:new-app`:

```
/plugin install agentfellows --marketplace agentfellows/agentfellows
```

It asks a few questions with options, then builds the app, runs it once for real and checks its page. [Build with a coding agent](https://agentfellows.dev/docs/coding-agents.html) explains it.

## Documentation

You'll find the documentation at **[agentfellows.dev/docs](https://agentfellows.dev/docs/introduction)**:

- **[Quickstart](https://agentfellows.dev/docs/quickstart):** a first agent, with a local model or an API provider.
- **[Concepts](https://agentfellows.dev/docs/concepts):** projects, agents, runs, approvals and the rest.
- **[Guides](https://agentfellows.dev/docs/agents):** each feature, from durable runs and budgets to memory and tools.
- **[Running it](https://agentfellows.dev/docs/running):** on one machine, on a server or on Kubernetes.
- **[Security](https://agentfellows.dev/docs/security):** what AgentFellows protects, and what is left for you to look after.
- **[API reference](https://agentfellows.dev/docs/api):** every operation of `/v1`.

The same pages live in [`docs/guide/`](docs/guide/src/SUMMARY.md), so you can read them offline or change them along with the code.

| SDK | Package | Install |
|---|---|---|
| TypeScript | [`@agentfellows/sdk`](sdk/) | `npm install @agentfellows/sdk` |
| Python | [`agentfellows`](sdk-python/) | `pip install agentfellows` |
| Rust | [`agentfellows-client`](control-plane/client/) | from this repository |
| Any HTTP client | [`openapi.json`](control-plane/server/openapi.json) | |

## Components

AgentFellows is one server built from components. Each is a folder in this repository with its own README, and each works on its own.

| Folder&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp; | What it does |
|---|---|
| [`control-plane/`](control-plane/) | **The server and its API,** `/v1`, with the console built in. Runs agents and keeps approvals, budgets and the audit log. |
| [`fella/`](fella/) | **The command line.** Starts every process on your machine, keeps it running and updates it. |
| [`coffer/`](coffer/) | **Credential broker.** Keys stay in your key store. An agent receives a one-use grant for one tool, which is redeemed outside the sandbox. |
| [`guard/`](guard/) | **Guardrails.** Control what agents can execute: each tool call is checked against your rules before it runs. |
| [`shift/`](shift/) | **Durable runs.** Webhooks, schedules and timers start runs that survive restarts. |
| [`lore/`](lore/) | **Memory.** What an agent remembers between runs, with how far to trust it. |
| [`armory/`](armory/) | **Connections.** Services such as GitHub, Slack and Linear, each described as data. |
| [`fs/`](fs/) | **Files.** File tools for agents over a folder or a bucket. |
| [`herald/`](herald/) | **Notifications** to the people agents work for. |
| [`post/`](post/) | **Rooms and briefs.** People and agents talk in rooms, and a lead agent and its team work one request together. |
| [`sdk/`](sdk/) | **The TypeScript SDK,** `@agentfellows/sdk` on npm. |
| [`sdk-python/`](sdk-python/) | **The Python SDK,** `agentfellows` on PyPI. |
| [`examples/`](examples/) | Applications built on the SDKs. |

[Agent Workspace](https://github.com/agentfellows/agent-workspace) runs the sandboxes, and lives in a repository of its own.

## Contributing

Contributions are welcome. Each folder is a product with its own README, which is a good place to start. [CONTRIBUTING.md](CONTRIBUTING.md) explains how to build, test and send a change, and how to sign the [CLA](CLA.md) with one comment. [GOVERNANCE.md](GOVERNANCE.md) explains how the project is run, and the [code of conduct](CODE_OF_CONDUCT.md) applies to everyone taking part. If you find a security issue, please report it privately. [SECURITY.md](SECURITY.md) explains how.

## License

Apache 2.0. See [LICENSING.md](LICENSING.md) for the details, and [TRADEMARK.md](TRADEMARK.md) for how to use the AgentFellows name and logo.
