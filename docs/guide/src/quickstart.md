# Quickstart

In this quickstart you run an agent on your own machine and ask it a question. The agent can use a local model or an API provider, whichever you prefer.

## What you need

- [Docker](https://docs.docker.com/get-started/get-docker/), running, if you want coding agents. If you have no Docker, `fella init` offers to [run without it](#without-docker).
- A model: a local model through [Ollama](https://ollama.com), or an API key from a provider.
- An Apple silicon Mac, or Linux on x86-64 or arm64.
- For the application in step 4: [Node](https://nodejs.org) 24 or later, or [uv](https://docs.astral.sh/uv/) for Python.

## 1. Install it

```sh
curl -fsSL https://raw.githubusercontent.com/agentfellows/agentfellows/main/install.sh | sh
```

The script installs `fella` and the programs it runs into `~/.local/bin`, after checking the package's checksum. If the folder isn't on your `PATH`, it tells you how to add it. If you prefer Homebrew:

```sh
brew install agentfellows/tap/fella
```

If you would rather build it yourself, see [Build from source](#build-from-source).

## 2. Make a system

`fella init` writes a system's settings and keys to a new folder, here `my-desk`, inside the folder you are in. Pick the steps for the model you use.

### Local model

With Ollama running, download the default model and create the system:

```sh
ollama pull qwen2.5:7b
fella init my-desk
```

To use a different Ollama model, add `--model NAME`.

### API provider

The provider's API needs to be compatible with Anthropic's Messages API. For example:

| Provider | Address | Model |
| --- | --- | --- |
| Anthropic | `https://api.anthropic.com` | `claude-sonnet-5-5` |
| DeepSeek | `https://api.deepseek.com/anthropic` | `deepseek-flash` |

1. Create the system with the model's name:

   ```sh
   fella init my-desk --model claude-sonnet-5-5
   ```

2. In `my-desk/fella.toml`, replace `http://127.0.0.1:11434` with the provider's address.
3. In `my-desk/env/agent-workspace`, set `AW_UPSTREAM_API_KEY` to your key.
4. Delete `my-desk/aw/prices.toml`. It sets the model's price to 0, which would make budgets count no cost.

### Without Docker

If Docker isn't there, `fella init` asks how you would like to run your system. Choose **Without Docker**, or ask for it directly:

```sh
fella init my-desk --local
```

The database then runs on your computer as an ordinary program, with its data in `my-desk`. It needs Postgres 18, which `fella init` offers to install with [Homebrew](https://brew.sh); on Linux, use [Postgres's own packages](https://www.postgresql.org/download/linux/).

Agents on the `talk` harness work fully: they hold conversations, call your tools and ask for approval. Coding agents need Docker, because each works in a sandbox kept apart from your files. If you install Docker later, run `fella restart` and they work in the same system.

## 3. Start it

Go to the new folder. `fella` commands work on the system in the folder you are in.

```sh
cd my-desk
fella up
```

On a Mac, this starts the system in the background, and again each time you log in. The first start downloads Postgres, so give it a minute. To check that every process is up:

```sh
fella status
```

`fella down` stops it. On Linux, run `fella up --foreground` instead: the system runs in that terminal until Ctrl-C stops it, so use a second terminal for the next step.

## 4. Ask an agent

Download the [`hello`](https://github.com/agentfellows/agentfellows/tree/main/examples/hello) example into a new folder beside `my-desk`, then run it in TypeScript or in Python, whichever you like:

```sh,ts
cd ..
mkdir hello && cd hello
echo '{ "type": "module" }' > package.json
curl -fsSLO https://raw.githubusercontent.com/agentfellows/agentfellows/main/examples/hello/hello.ts
npm install @agentfellows/sdk
node --env-file="../my-desk/app.env" hello.ts "What is a message queue?"
```

```sh,python
cd ..
mkdir hello && cd hello
curl -fsSLO https://raw.githubusercontent.com/agentfellows/agentfellows/main/examples/hello/hello.py
uv run --env-file "../my-desk/app.env" --with agentfellows hello.py "What is a message queue?"
```

The agent answers in a few sentences. [`hello.ts`](https://github.com/agentfellows/agentfellows/blob/main/examples/hello/hello.ts) or [`hello.py`](https://github.com/agentfellows/agentfellows/blob/main/examples/hello/hello.py) is the whole application: it creates the agent the first time, asks for a run and waits for it to end.

## 5. Open the console

The console shows every run, what it cost and what it did. In `my-desk`, invite yourself, then open the link it prints:

```sh
fella invite "Your name"
```

The page makes a passkey for you, which can be your device's screen lock or a security key, and you join as an admin. [Give people access](console-access.md) shows how to invite others.

## If something goes wrong

- **`postgres` failed:** Docker is most likely closed or not installed. Open it, wait until it says it is running, then run `fella down` and `fella up`.
- **"No such file" or "no fella.toml":** you are in another folder. Go to `my-desk` first.
- **Another process isn't `ready`:** `fella logs PROCESS` shows why.
- **The answer is empty:** some local models spend their whole reply thinking. The default model, `qwen2.5:7b`, answers reliably.
- **The run ends with an error:** with Ollama, check that it is running and has the model (`ollama list`). With an API provider, check the address, the key and the model's name.

## Build from source

Building needs [Rust](https://rustup.rs), [Go](https://go.dev/dl/) 1.26 or later, Git, a C compiler, `make` and OpenSSL's headers:

| System | Command |
|---|---|
| macOS, with [Homebrew](https://brew.sh) | `xcode-select --install`, then `brew install openssl@3` |
| Debian and Ubuntu | `sudo apt install git build-essential pkg-config libssl-dev` |

AgentFellows runs agents through [agent-workspace](https://github.com/agentfellows/agent-workspace), which lives in a repository of its own. Clone the two side by side and build both:

```sh
git clone https://github.com/agentfellows/agent-workspace
git clone https://github.com/agentfellows/agentfellows
(cd agent-workspace && make build)
cd agentfellows
cargo build -p fella -p agentfellows-server
```

From then on, use `target/debug/fella` in place of `fella`, and give `fella init` the sandbox program with `--aw ../agent-workspace/bin/aw`.

## Next steps

- Build a small app around your agent in the [tutorial](tutorial.md): follow a run as it works, keep a conversation going and see what each answer cost.
- Read the [core concepts](concepts.md) for the ideas the guide uses.
- Give an agent [tools](tools.md), with a person's [approval](approvals.md) for the sensitive ones.
