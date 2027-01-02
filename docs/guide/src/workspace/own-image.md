# Your own image

`workspace.image` names the sandbox image. The default images hold Node and git, so a project in another language needs an image that has its tools.

```yaml
workspace:
  image: python-agent:latest
agent:
  harnesses: [claude-code]
```

## Start from a default image

The simplest way is to add to a default image:

```dockerfile
FROM agent-workspace/claude-code:latest
USER root
RUN apt-get update \
 && apt-get install -y --no-install-recommends python3 python3-venv \
 && rm -rf /var/lib/apt/lists/*
USER node
```

```sh
docker build -t python-agent:latest .
```

## Start from the base

Every release after 0.5.0 also publishes an image named `base`. It holds everything a sandbox needs from Agent Workspace and no agent, so you can add the agent yourself and choose its version:

```dockerfile
FROM ghcr.io/agentfellows/agent-workspace/base:<version>
USER root
RUN npm install -g opencode-ai@1.19.6
USER node
```

Replace `<version>` with your `aw`'s version, which `aw version` prints. The same four lines work for Claude Code and pi, with their npm packages. The base already holds `aw-tool` and the start scripts, so the image needs nothing else from us.

The base works with the agents `aw` supports. A new agent also needs code in `aw` to start it, which an image alone can't add.

## What an image needs

An image needs the following:

| Needed | Why |
|---|---|
| Linux, for your machine's architecture, with `/bin/sh` | The sandbox runs it |
| The agent's program on `PATH`: `claude`, `opencode`, `pi` or `goose` | `aw` starts it |
| `aw-tool`, in `/usr/local/bin` | Needed only for sessions with tools |
| `aw-pi` or `aw-goose` | Needed only for pi or goose, where they set the agent up for the session |
| A user who can write `/workspace` | On macOS. On Linux, `aw` runs the sandbox as your user |

The image doesn't need to be trusted. The key, the budget, the clock and the network are held outside it, so a hostile image can do no more than the agent in it.

## Next steps

- Name your image in [the session file](session-file.md).
- Read what the image can't reach in [Security](security.md).
