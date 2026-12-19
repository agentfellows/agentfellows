# Quickstart

Run an agent on your own machine and ask it a question. The agent can use a local model or an API provider.

## What you need

- [Docker](https://docs.docker.com/get-started/get-docker/), running. The database runs in it.
- A model: a local model through [Ollama](https://ollama.com), or an API key from a provider.
- An Apple silicon Mac, or Linux on x86-64 or arm64.
- For the application in step 4: [Node](https://nodejs.org) 24 or later, or [uv](https://docs.astral.sh/uv/) for Python.

## 1. Install it

```sh
curl -fsSL https://raw.githubusercontent.com/agentfellows/agentfellows/main/install.sh | sh
```

It installs `fella` and the programs it runs into `~/.local/bin`, after checking the package's checksum, and says how to add the folder to your `PATH` if it is not there. Or, with Homebrew:

```sh
brew install agentfellows/tap/fella
```

To build it yourself instead, see [Build from source](#build-from-source).

## 2. Make a system

`fella init` writes a system's settings and keys to a folder, here `~/my-desk`. Follow the steps for the model you use.

### Local model

With Ollama running, download the default model and make the system:

```sh
ollama pull qwen2.5:7b
fella init ~/my-desk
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
   fella init ~/my-desk --model claude-sonnet-5-5
   ```

2. In `~/my-desk/fella.toml`, replace `http://127.0.0.1:11434` with the provider's address.
3. In `~/my-desk/env/agent-workspace`, set `AW_UPSTREAM_API_KEY` to your key.
4. Delete `~/my-desk/aw/prices.toml`. It sets the model's price to 0, and budgets would count no cost.

## 3. Start it

```sh
fella up --foreground -c ~/my-desk/fella.toml
```

The first start downloads Postgres. Leave it running, and use a second terminal for the next step. Ctrl-C stops everything.

To see whether every process is up:

```sh
fella status -c ~/my-desk/fella.toml
```

## 4. Ask an agent

Download the [`hello`](https://github.com/agentfellows/agentfellows/tree/main/examples/hello) example into a new folder, then run it in TypeScript or in Python:

```sh,ts
mkdir hello && cd hello
echo '{ "type": "module" }' > package.json
curl -fsSLO https://raw.githubusercontent.com/agentfellows/agentfellows/main/examples/hello/hello.ts
npm install @agentfellows/sdk
node --env-file="$HOME/my-desk/app.env" hello.ts "What is a message queue?"
```

```sh,python
mkdir hello && cd hello
curl -fsSLO https://raw.githubusercontent.com/agentfellows/agentfellows/main/examples/hello/hello.py
uv run --env-file "$HOME/my-desk/app.env" --with agentfellows hello.py "What is a message queue?"
```

The agent answers in a few sentences. [`hello.ts`](https://github.com/agentfellows/agentfellows/blob/main/examples/hello/hello.ts) or [`hello.py`](https://github.com/agentfellows/agentfellows/blob/main/examples/hello/hello.py) is the whole application. It creates the agent the first time, asks for a run and waits for it to end.

## If something goes wrong

- **A process is not `ready`:** `fella logs PROCESS -c ~/my-desk/fella.toml` shows why.
- **The answer is empty:** some local models spend their whole reply thinking. Use the default model, `qwen2.5:7b`.
- **The run ends with an error:** with Ollama, check that it is running and has the model (`ollama list`). With an API provider, check the address, the key and the model's name.

## Build from source

You need [Rust](https://rustup.rs), [Go](https://go.dev/dl/) 1.26 or later, Git, a C compiler, `make` and OpenSSL's headers:

| System | Command |
|---|---|
| macOS, with [Homebrew](https://brew.sh) | `xcode-select --install`, then `brew install openssl@3` |
| Debian and Ubuntu | `sudo apt install git build-essential pkg-config libssl-dev` |

AgentFellows runs agents through [agent-workspace](https://github.com/agentfellows/agent-workspace), a repository of its own. Put the two side by side and build both:

```sh
git clone https://github.com/agentfellows/agent-workspace
git clone https://github.com/agentfellows/agentfellows
(cd agent-workspace && make build)
cd agentfellows
cargo build -p fella -p agentfellows-server
```

Then use `target/debug/fella` in place of `fella`, and give `fella init` the sandbox program: `--aw ../agent-workspace/bin/aw`.

## Next

Read the [main ideas](concepts.md), then give an agent [tools](tools.md), with a person's [approval](approvals.md).
