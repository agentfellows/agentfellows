# Quickstart

Run an agent on your own machine and ask it a question. The agent can use a local model or an API provider.

## What you need

- [Docker](https://docs.docker.com/get-started/get-docker/), running. The database runs in it.
- A model: [Ollama](https://ollama.com) on your machine, or an API key from a provider.
- [Rust](https://rustup.rs) and [Go](https://go.dev/dl/) 1.26 or later.
- For the application in step 4: [Node](https://nodejs.org) 24 or later with [pnpm](https://pnpm.io), or [uv](https://docs.astral.sh/uv/) for Python.
- Git, a C compiler, `make` and OpenSSL's headers:

  | System | Command |
  |---|---|
  | macOS, with [Homebrew](https://brew.sh) | `xcode-select --install`, then `brew install openssl@3` |
  | Debian and Ubuntu | `sudo apt install git build-essential pkg-config libssl-dev` |

## 1. Build it

AgentFellows runs agents through [agent-workspace](https://github.com/agentfellows/agent-workspace), a repository of its own. Put the two side by side:

```sh
git clone https://github.com/agentfellows/agent-workspace
git clone https://github.com/agentfellows/agentfellows
(cd agent-workspace && make build)
cd agentfellows
cargo build -p fella -p agentfellows-server
```

## 2. Make a system

`fella init` writes a system's settings and keys to a folder, here `~/my-desk`. Follow the steps for the model you use.

### Local model

With Ollama running, download the default model and make the system:

```sh
ollama pull qwen2.5:7b
target/debug/fella init ~/my-desk --aw ../agent-workspace/bin/aw
```

To use another Ollama model, add `--model NAME`.

### API provider

The provider's API must be compatible with Anthropic's Messages API. For example:

| Provider | Address | Model |
| --- | --- | --- |
| Anthropic | `https://api.anthropic.com` | `claude-sonnet-5-5` |
| DeepSeek | `https://api.deepseek.com/anthropic` | `deepseek-flash` |

1. Make the system with the model's name:

   ```sh
   target/debug/fella init ~/my-desk --aw ../agent-workspace/bin/aw \
     --model claude-sonnet-5-5
   ```

2. In `~/my-desk/fella.toml`, replace `http://127.0.0.1:11434` with the provider's address.
3. In `~/my-desk/env/agent-workspace`, set `AW_UPSTREAM_API_KEY` to your key.
4. Delete `~/my-desk/aw/prices.toml`. It sets the model's price to 0, and budgets would count no cost.

## 3. Start it

```sh
target/debug/fella up --foreground -c ~/my-desk/fella.toml
```

The first start downloads Postgres. Leave it running, and use a second terminal in the same folder for the next step. Ctrl-C stops everything.

To see whether every process is up:

```sh
target/debug/fella status -c ~/my-desk/fella.toml
```

## 4. Ask an agent

In TypeScript or in Python:

```sh,ts
(cd sdk && pnpm install)
cd examples/hello && pnpm install
node --env-file="$HOME/my-desk/app.env" hello.ts "What is a message queue?"
```

```sh,python
cd examples/hello
uv run --env-file "$HOME/my-desk/app.env" --with ../../sdk-python hello.py "What is a message queue?"
```

The agent answers in a few sentences. [`hello.ts`](https://github.com/agentfellows/agentfellows/blob/main/examples/hello/hello.ts) or [`hello.py`](https://github.com/agentfellows/agentfellows/blob/main/examples/hello/hello.py) is the whole application. It creates the agent the first time, asks for a run and waits for it to end. The Python one needs [uv](https://docs.astral.sh/uv/) in place of Node and pnpm.

## If something goes wrong

- **A process is not `ready`:** `target/debug/fella logs PROCESS -c ~/my-desk/fella.toml` shows why.
- **The answer is empty:** some local models spend their whole reply thinking. Use the default model, `qwen2.5:7b`.
- **The run ends with an error:** with Ollama, check that it is running and has the model (`ollama list`). With an API provider, check the address, the key and the model's name.

## Next

Read the [main ideas](concepts.md), then give an agent [tools](tools.md), with a person's [approval](approvals.md).
