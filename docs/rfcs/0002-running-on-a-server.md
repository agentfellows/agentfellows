# RFC 0002: Running on a server

- **Status:** Accepted, 2026-12-05: build every way to run it, self-hosted only, each question as recommended. Steps 1 to 4 built; step 5 (one-click templates for hosted platforms) not planned, and step 6 open.
- **Date:** 2026-12-05

## Summary

AgentFellows runs on one machine today: `fella init` makes a system in a folder and `fella up` starts its parts. The site promises more: `docker compose up`, `helm install agentfellows`, one-click deploys to Railway and Render, and `npm install @agentfellows/sdk`. None of these exists. This RFC builds them in order, each on the one before: images, then one compose file, then a Helm chart, then the one-click templates. The SDK is published at the first public release.

## Where it stands

| The site says | Today |
|---|---|
| `docker compose up` | Each product has a `compose.yaml` with Postgres for its tests. None runs the system |
| `helm install agentfellows` | No chart |
| Deploy to Railway and Render | No templates |
| `npm install @agentfellows/sdk` | Built, `"private": true`. RFC 0001: published once the repository is public |
| `brew install agentfellows/tap/fella` | The tap `agentfellows/homebrew-tap` exists, empty until the first release |

There is no container image of any program.

## The parts of a system

`fella init` writes these parts into `fella.toml`, started in this order:

| Part | What it does | On a server |
|---|---|---|
| `postgres` | The database | Postgres 18, bundled or managed |
| `database`, `migrate`, `project` | Make the role, the schema and the first project and key | One job before the others start |
| `broker` | `fella-broker serve`: the only program that reads a key to an outside service | Long-running; answers on a Unix socket |
| `agent-workspace` | `aw serve`: runs each agent in a sandbox, through a gateway that holds the model key | Long-running; needs a container runtime |
| `server` | `fella-server serve`: the API | Long-running; reaches the broker's socket |

The broker and the server talk over a Unix socket, so they share a folder: one Pod in Kubernetes, one shared volume in compose.

## What decides the design: sandboxes

agent-workspace starts each sandbox through the `docker` command (or Apple's `container` on a Mac). On a server it needs a Docker daemon it can drive:

| Where | Docker for sandboxes | Consequence |
|---|---|---|
| A virtual machine (Hetzner, AWS, Google Cloud) with Docker | Yes, through the host's socket | The whole system runs. Mounting the socket gives agent-workspace's container control of the host's Docker, so only agent-workspace gets it |
| Kubernetes | No socket on current clusters | Docker in a privileged sidecar, or a sandbox provider that makes a Pod per session |
| Railway, Render, Fly.io's apps | No privileged containers | Sandboxes cannot run there |

Driving the host's Docker from inside a container has two consequences, both from how agent-workspace starts a session:

- The edge reaches the gateway at `host.docker.internal` on the gateway's port, so that port must be on the host. agent-workspace's container uses the host's network.
- Each session's workspace is mounted into its sandbox by its path on the host, so agent-workspace's data folder has the same path inside its container and on the host.

Both hold on Linux. The edge and the agents' images are agent-workspace's, published as its RFC 0024 proposes; until they are, the compose file builds them.

agent-workspace's `none` provider runs the harness with no isolation. It is for local experiments, and no deploy here uses it.

## Proposal

### 1. Images

A release tag builds and pushes, for `linux/amd64` and `linux/arm64`:

- `agentfellows`: `fella-server`, `fella-broker` and `fella-fs` on a small Debian base with `git` (the server fetches plugins with it), one program chosen by the command.
- `aw`: agent-workspace's `aw` with the Docker client, built from the agent-workspace commit the release workflow already pins, so the server and the agent-workspace it was tested with ship together.

Published to GitHub's registry, `ghcr.io/agentfellows/agentfellows` and `ghcr.io/agentfellows/aw`, pulled by version and checked by digest.

### 2. One compose file

`deploy/compose.yaml` runs the whole system on a host with Docker: Postgres, the setup job, the broker and the server sharing a volume, and agent-workspace with the host's Docker socket. Settings in one `.env`: the model provider's address and key, the public address, the first person's email. An Ollama service is an optional profile, for a local model.

Exit: on a fresh Linux machine, `docker compose up` and the quickstart's one task get one agent's answer.

### 3. A Helm chart

`deploy/helm/agentfellows`: the setup as a Job, the broker and the server in one Pod with the socket in an `emptyDir`, agent-workspace in its own Pod with Docker as a privileged sidecar. Postgres is a connection string; a bundled one is optional, for trying it. A Pod-per-session sandbox provider, without privilege, is agent-workspace's to propose in its own RFC; the chart switches to it when it exists.

Exit: `helm install` on a local cluster (kind) passes the same quickstart in CI.

### 4. One-click deploys

Render takes a `render.yaml` blueprint and a deploy button; Railway takes a template made from the images. Both run Postgres, the setup, the broker and the server. Neither can run sandboxes, so the template asks for the address of an agent-workspace running elsewhere, on a machine with Docker, and the deploy guide says how to run one there with the `aw` image.

Exit: each button, from a new account, gives a server that answers `/v1/health` and runs the quickstart's task through an agent-workspace on a separate machine.

### 5. The SDK and the tap

The SDK's package is made ready to publish (`0.1.0`, the files it ships, provenance from CI) and published with the first public release, as RFC 0001 decided. `fella`'s formula goes into `agentfellows/homebrew-tap` with the first release.

### Out of scope

A hosted AgentFellows. AgentFellows is self-hosted only.

## Testing

`.github/workflows/deploy.yml` runs when `deploy/` or a program's code changes: it builds the images, brings the compose file up and runs the quickstart's task against it, and lints and installs the chart on kind.

## Security

- The Docker socket is given to agent-workspace alone, and the deploy guide says what that gives it.
- The broker's keys and the model key are settings of the deploy (a compose `.env`, Kubernetes Secrets, the platform's secret settings), never in an image.
- The server listens behind TLS that the platform or a reverse proxy provides; the compose file binds to localhost unless told otherwise.

## Questions

1. **Sandboxes where Docker is not offered.** Recommended: as above. Railway and Render run without sandboxes and point at an agent-workspace elsewhere, and Kubernetes uses a privileged sidecar until a Pod-per-session provider exists. The other way is to offer Railway and Render only once that provider exists, and take their buttons off the site until then.
2. **The model in the compose file.** Recommended: a provider's address and key in `.env`, with Ollama as an optional profile, since a local model needs a large machine.

## Steps

1. Decide the questions. Exit: this RFC accepted.
2. The images, built by the release workflow. Exit: a test tag pushes both, for both architectures.
3. The compose file and its CI. Exit: as in "One compose file".
4. The chart and its CI. Exit: as in "A Helm chart".
5. The one-click templates and the deploy guide. Exit: as in "One-click deploys".
6. The site's promises checked against what exists, and the rest taken off.
