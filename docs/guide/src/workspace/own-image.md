# Your own image

`workspace.image` names the sandbox image. The default images hold Node and git; a project in another language needs an image with its tools.

```yaml
workspace:
  image: python-agent:latest
agent:
  harnesses: [claude-code]
```

## Starting from a default image

The simplest image adds to a default one:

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

## What an image needs

| Needed | Why |
|---|---|
| Linux, for your machine's architecture, with `/bin/sh` | The sandbox runs it |
| The agent's program on `PATH`: `claude`, `opencode`, `pi`, `kodelet` or `goose` | `aw` starts it |
| `aw-tool`, in `/usr/local/bin` | Only for sessions with tools |
| `aw-pi`, `aw-kodelet` or `aw-goose` | Only for pi, Kodelet or goose: they set the agent up for the session |
| A user who can write `/workspace` | On macOS. On Linux, `aw` runs the sandbox as your user |

The image does not need to be trusted. The key, the budget, the clock and the network are held outside it, so a hostile image can do no more than the agent in it.
