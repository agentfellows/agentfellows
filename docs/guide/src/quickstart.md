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

The script shows the download, checks it, and puts `fella` and the programs it runs in `~/.local/bin`. It offers to add that folder to your `PATH`, then goes straight on to step 2.

If you prefer Homebrew, install it and start step 2 yourself:

```sh
brew install agentfellows/tap/fella
fella init
```

If you would rather build it yourself, see [Build from source](#build-from-source).

## 2. Make a system

`fella init` takes you through four steps, and ends with the console open in your browser:

1. **Folder.** Everything the system keeps goes in one folder. Press Enter for `my-desk`, in the folder you are in, or type another.
2. **Model.** Choose your provider and a model from the lists, with the arrow keys or by typing part of a name, then paste your API key. It is tried with the provider right away, so you know that it works. New agents start with this model, and each can use another later.
3. **Start.** Each part of the system shows a ✓ as it comes up. The first time, this downloads Postgres, so give it a minute.
4. **Console.** You are invited as an admin, and the console opens. Choose how you sign in, such as your fingerprint. The Overview then shows your first steps, starting with your first agent.

On a Mac, the system runs in the background from then on, and starts again each time you log in. On Linux it runs in that terminal until Ctrl-C stops it, so use a second terminal for the steps below.

### Your API key

`fella` never writes your provider's key to a file, and no agent sees it.

| Computer | The key is in |
|---|---|
| Mac | The Keychain |
| Linux with a desktop | The desktop's keyring, when `secret-tool` is installed (`libsecret-tools` on Debian and Ubuntu) |
| Linux server | Nowhere: set `AW_UPSTREAM_API_KEY` in the environment where you start `fella` |

The variable is used first wherever it is set. If you had no key yet, or want to change it, run these in `my-desk`:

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

## 3. Stop and start it

Go to the system's folder. `fella` commands work on the system in the folder you are in.

```sh
cd my-desk
fella status    # how each process is
fella down      # stop it
fella up        # start it again
```

On Linux, Ctrl-C stops the system and `fella up --foreground` starts it.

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

## 5. Invite people

The console shows every run, what it cost and what it did. To add a person, or to join on another device, run this in `my-desk` and give them the link it prints:

```sh
fella invite "Their name"
```

The link works once, within 24 hours. The page makes a passkey for them, which can be their device's screen lock or a security key. [Give people access](console-access.md) shows more.

## If something goes wrong

- **`postgres` failed:** `fella up` shows the end of its log. If Docker is closed, open it, wait until it says it is running, then run `fella up` again.
- **macOS doesn't let `fella` use your Documents folder:** macOS asks once whether `fella` may use Documents, Desktop or Downloads, and doesn't ask again after **Don't Allow**. Open System Settings, **Privacy & Security**, **Files & Folders**, turn the folder on under `fella`, then run `fella up`. A system in another folder, such as one in your home folder, needs no permission.
- **"No such file" or "no fella.toml":** you are in another folder. Go to `my-desk` first.
- **Another process isn't `ready`:** `fella logs PROCESS` shows why.
- **The answer is empty:** some local models spend their whole reply thinking. `qwen2.5:7b` answers reliably.
- **The run ends with an error:** set your API key again with `fella key`, then `fella restart`, and check that your account with the provider has credit. With Ollama, check that it is running and has the model (`ollama list`).

## Another model

You choose the model for new agents at setup, and each agent can use another later, in its settings in the console. `--model` skips the question for an Anthropic or DeepSeek model:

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

`fella init` lists Anthropic, DeepSeek, Moonshot AI, MiniMax and OpenRouter. OpenRouter also serves OpenAI's and Google's models, whose own APIs use another format and can't be used directly yet.

Any other provider works if it takes Anthropic's Messages format, often called "Anthropic-compatible". Choose **Another provider**, then give its address and the model's name. If budgets should count that model's exact cost, put its price in `aw/prices.toml`; a model without one is counted at the highest price known.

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
