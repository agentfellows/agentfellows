# RFC 0005: A sandbox base for every agent

- **Status:** Accepted, 2027-01-02; built
- **Date:** 2027-01-02

## Summary

The image `sandbox-claude-code-base` becomes `sandbox-base`. It holds what an agent's image needs and no agent, and nothing in it is about one agent.

The recipe that adds Claude Code moves out of that image and into the `aw` image. A start that was asked for Claude Code builds its image on the base, as before.

agent-workspace made the same change to its own images, in its RFC 0039.

## Why

**The name said the wrong thing.** Since 0.6.0 no published image holds Claude Code, because Claude Code is Anthropic's own program and is not open source. The base was still named after it. Someone reading the list of packages could take `sandbox-claude-code-base` for an image that ships Claude Code.

**The base is useful to more than one agent.** It holds Linux, Node, git, Python and `aw-tool`. That is the start of an image for any agent, and for a project that needs its own tools.

## Design

### The image

`scripts/sandbox-images.sh` builds `sandbox-base` as it built the old one: from agent-workspace's Dockerfile for Claude Code, without the line that installs Claude Code. The script stops when that Dockerfile installs Claude Code in any other way, so a changed Dockerfile cannot put Claude Code into a pushed image.

The release pushes five sandbox images: `sandbox-edge`, `sandbox-base`, `sandbox-opencode`, `sandbox-pi` and `sandbox-goose`.

### The recipe

The recipe is a file in this repository, `deploy/images/claude-code.Dockerfile`:

```dockerfile
ARG BASE
FROM $BASE
USER root
RUN npm install -g @anthropic-ai/claude-code@2.1.358
USER node
```

The `aw` image carries it at `/usr/share/agentfellows/claude-code.Dockerfile`. Every start that makes Claude Code's image already runs in the `aw` image or pulls it:

| Where | How it reads the recipe |
|---|---|
| Docker Compose, with `FELLA_CLAUDE_CODE=on` | The `sandbox-images` service runs in the `aw` image, and builds from the file there |
| The Helm chart, with `sandbox.claudeCode=true` | The `sandbox-images` container runs in the `aw` image, and does the same |
| A rented sandbox host, with `FELLA_HOST_CLAUDE_CODE=on` | The host prints the file from the `aw` image, and builds from that |

### The version of Claude Code

The recipe names one version, written in the file. Before, the release read whichever version was newest on the day it ran. A fixed version makes a release the same whenever it is built, and a change of version is a change someone reviews.

A person raises it at a release: it is a step in [`docs/releasing.md`](../releasing.md). The `deploy` workflow starts a system with Claude Code turned on and runs an agent on it, so a version that does not work is found before a release.

## What it does not do yet

agent-workspace's new base also holds what starts pi and goose, and OpenCode's checked shell, so any agent it supports can be added to it (its RFC 0039). `sandbox-base` gets those when this repository moves to an agent-workspace that has them. Until then it is the base for Claude Code's image and for a project's own tools.

## Alternatives

- **Keep the recipe in the base.** The base would then still hold a file about one agent.
- **Read the newest version of Claude Code at each release,** as before. The recipe is now built into the `aw` image, which the release builds for two architectures on two machines. Each would ask npm by itself and could get a different answer.
- **Build the other agents' images on the base.** Measured on the 0.6.5 images, they already share their first six layers with it, 129 MB compressed, because agent-workspace's Dockerfiles start with the same lines.

## Moving to it

A system that turned Claude Code on has nothing to do: the start of the next release pulls `sandbox-base`. An image someone built on `sandbox-claude-code-base` is built on `sandbox-base` from then on. Releases up to 0.6.5 keep pulling the old image, so its package stays while those releases are in use.
