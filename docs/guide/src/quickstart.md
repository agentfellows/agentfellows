# Quickstart

In this quickstart you run an agent on your own machine and ask it a question. You bring an API key from a model provider, such as Anthropic; a [local model](#another-model) works too.

## What you need

- [Docker](https://docs.docker.com/get-started/get-docker/), running, if you want coding agents. If you have no Docker, `fella init` offers to [run without it](#without-docker).
- An API key from a model provider, such as [Anthropic](https://platform.claude.com), [DeepSeek](https://platform.deepseek.com) or [another](#another-provider) whose API is compatible with Anthropic's. For a model on your own computer, see [Another model](#another-model).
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

In the folder where you want your system, run:

```sh
fella init
```

It asks two things: which folder the system goes in, and your API key. Press Enter to take the folder it offers, `my-desk`, then paste the key. With an Anthropic key, agents use `claude-sonnet-5-5`. For any other provider, it also asks for the provider's address and the model's name.

No agent sees the key. Where it is kept depends on your computer:

| Computer | The key is in |
|---|---|
| Mac | The Keychain |
| Linux with a desktop | The desktop's keyring, when `secret-tool` is installed (`libsecret-tools` on Debian and Ubuntu) |
| Linux server | A file only you can read, `my-desk/env/agent-workspace` |

If you have no key yet, press Enter. To add it later, or to change it, run these in `my-desk`:

```sh
fella key
fella restart
```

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

- **`postgres` failed:** `fella up` shows the end of its log. If Docker is closed, open it, wait until it says it is running, then run `fella up` again.
- **macOS doesn't let `fella` use your Documents folder:** macOS asks once whether `fella` may use Documents, Desktop or Downloads, and doesn't ask again after **Don't Allow**. Open System Settings, **Privacy & Security**, **Files & Folders**, turn the folder on under `fella`, then run `fella up`. A system in another folder, such as one in your home folder, needs no permission.
- **"No such file" or "no fella.toml":** you are in another folder. Go to `my-desk` first.
- **Another process isn't `ready`:** `fella logs PROCESS` shows why.
- **The answer is empty:** some local models spend their whole reply thinking. `qwen2.5:7b` answers reliably.
- **The run ends with an error:** set your API key again with `fella key`, then `fella restart`, and check that your account with the provider has credit. With Ollama, check that it is running and has the model (`ollama list`).

## Another model

`--model` names another model when you make a system. For a different one from Anthropic or DeepSeek, `fella init` still asks for your key:

```sh
fella init my-desk --model claude-opus-5-5
```

### A local model

A model on your own computer is free and private, and needs no key. With [Ollama](https://ollama.com) running, download one and name it:

```sh
ollama pull qwen2.5:7b
fella init my-desk --model qwen2.5:7b
```

To move a system you already have to a local model:

1. In `fella.toml`, replace the address after `--upstream` with `http://127.0.0.1:11434`.
2. In `app.env`, set `FELLA_MODEL=qwen2.5:7b`.
3. Write the model's price, 0, to `aw/prices.toml`:

   ```toml
   [[model]]
   prefix = "qwen2.5"
   input = 0
   output = 0
   cache_read = 0
   cache_write_5m = 0
   cache_write_1h = 0
   ```

4. Run `fella restart`. Agents you made before keep the model they were given, until you change it in the console.

### Another provider

Any provider whose API is compatible with Anthropic's Messages API works: paste its key, then give `fella init` the provider's address and the model's name when it asks. OpenAI's and Google's own APIs work differently, and can't be used yet. If budgets should count a model's exact cost, put its price in `aw/prices.toml`; a model without one is counted at the highest price known.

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
