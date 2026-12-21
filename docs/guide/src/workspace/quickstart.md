# Quickstart

In a few steps you'll build `aw` and run an agent on a task in a sandbox.

## Before you start

- [Go](https://go.dev/dl/) 1.26 or later, `make` and `git`.
- [Docker](https://docs.docker.com/get-started/get-docker/), running. On a Mac with Apple silicon and macOS 26, Apple's `container` tool works in its place.
- A model: an Anthropic API key, or a service with Anthropic's Messages API, such as [Ollama](https://ollama.com).

## Build it

```sh
git clone https://github.com/agentfellows/agent-workspace
cd agent-workspace
make build    # bin/aw
make image    # the sandbox images, for Docker
```

`make image` builds an image for each agent, and one for the edge. For Apple's containers, run `make image-apple` instead.

## Run a session

With an Anthropic key:

```sh
export AW_UPSTREAM_API_KEY=sk-ant-...
bin/aw run -f examples/manifests/headless.yaml --prompt "List the files here and describe them"
```

With a local model, through Ollama:

```sh
ollama pull qwen2.5:7b
export AW_UPSTREAM_API_KEY=ollama    # Ollama ignores the key, but aw needs one
mkdir -p ~/.agent-workspace
cat >> ~/.agent-workspace/prices.toml <<'EOF'
[[model]]
prefix = "qwen2.5"
input = 0
output = 0
EOF
bin/aw run -f examples/manifests/local.yaml --upstream http://127.0.0.1:11434 \
  --prompt "Write hello.js, run it with node and show what it printed"
```

The price row makes the local model free. Without it, a model that is missing from the price table is charged at the highest price in it.

`aw` prints the session's ID, the agent's output, and the requests, tokens and cost.

## Look at what happened

```sh
bin/aw sessions          # every session, with its outcome and cost
bin/aw events ID         # a session's record, as JSON lines
bin/aw watch ID          # time, spend and events as they happen
```

If you leave out `--prompt`, the agent opens in your terminal instead.

## Next steps

- [The session file](session-file.md): the workspace, the agent, the budget and the network.
- [Run sessions from your application](serve.md): sessions over HTTP.
