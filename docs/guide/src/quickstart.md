# Quickstart

From nothing to one agent answering one question, on a model on your own machine. Nothing is sent to a model provider.

## What you need

- [Docker](https://docs.docker.com/get-started/get-docker/), running: the database is in it.
- [Ollama](https://ollama.com), running.
- [Rust](https://rustup.rs), [Go](https://go.dev/dl/) 1.26 or later, and [Node](https://nodejs.org) 24 or later with [pnpm](https://pnpm.io).

## 1. Build it

AgentFellows runs agents through [agent-workspace](https://github.com/kannandreams/agent-workspace), a repository of its own. Put the two side by side:

```sh
git clone https://github.com/kannandreams/agent-workspace
git clone https://github.com/kannandreams/agentfellows
(cd agent-workspace && make build)
cd agentfellows
cargo build -p fella -p agentfellows-server
ollama pull qwen2.5:7b
```

## 2. Make a system

```sh
target/debug/fella init ~/my-desk --aw ../agent-workspace/bin/aw
```

This writes a folder with everything the system needs, its own keys included. It starts nothing.

## 3. Start it

```sh
target/debug/fella up --foreground -c ~/my-desk/fella.toml
```

The first start downloads Postgres. Leave it running, and use a second terminal in the same folder for the next step. Ctrl-C stops everything.

To see whether every part is up:

```sh
target/debug/fella status -c ~/my-desk/fella.toml
```

## 4. Ask an agent

```sh
(cd sdk && pnpm install)
cd examples/hello && pnpm install
node --env-file="$HOME/my-desk/app.env" hello.ts "What is a message queue?"
```

The agent, Ada, answers in a few sentences. [`hello.ts`](https://github.com/kannandreams/agentfellows/blob/main/examples/hello/hello.ts) is the whole application: it makes Ada the first time, asks for a run, and waits for it to end.

## If something goes wrong

- **A part is not `ready`:** `target/debug/fella logs PART -c ~/my-desk/fella.toml` shows why.
- **The answer is empty:** some models spend their whole reply thinking. Use the default model, `qwen2.5:7b`.
- **The run ends with an error:** check that Ollama is running and has the model (`ollama list`).

## Next

Read the [concepts](concepts.md), then give an agent [tools, with a person's approval](tools-and-approvals.md).
