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

## What an image needs today

| Needed | Why |
|---|---|
| Linux, for your machine's architecture, with `/bin/sh` | The sandbox runs it |
| The agent's program on `PATH`: `claude`, `opencode`, `pi` or `kodelet` | `aw` starts it |
| `aw-tool`, in `/usr/local/bin` | Only for sessions with tools |
| `aw-pi` or `aw-kodelet` | Only for pi or Kodelet: they set the agent up for the session |
| A user who can write `/workspace` | On macOS. On Linux, `aw` runs the sandbox as your user |

The image does not need to be trusted. The key, the budget, the clock and the network are held outside it, so a hostile image can do no more than the agent in it.

## Planned: images without agent-workspace's files

[RFC 0024](https://github.com/kannandreams/agent-workspace/blob/main/docs/rfcs/0024-sandbox-images.md) moves `aw-tool` and the start scripts out of the images, into a kit `aw` mounts read-only at `/opt/aw` when a session starts. Any Linux image with an agent will then work, and an image will change only when its agent does. It also publishes ready-made images for each agent, so `make image` is no longer needed.
