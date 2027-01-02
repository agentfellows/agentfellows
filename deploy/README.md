# Running AgentFellows on a server

These are the ways to run a whole system somewhere other than a laptop ([RFC 0002](../docs/rfcs/0002-running-on-a-server.md)). On a laptop, `fella init` and `fella up` are still the way to go.

## Images

| Image | Holds | Runs as |
|---|---|---|
| `ghcr.io/agentfellows/agentfellows` | `fella-server`, `fella-broker`, `fella-fs` and `git` | A user of its own, in `/data` |
| `ghcr.io/agentfellows/aw` | agent-workspace's `aw`, the Docker client, and the recipe a start uses to add Claude Code | root, since it drives the host's Docker |
| `ghcr.io/agentfellows/fella-judge` | llama.cpp's server and a start script that fetches the command judge's model, Qwen3.5 9B, into `/models` the first time and checks its SHA-256 (RFC 0066). Optional: `--profile judge` | A user of its own, in `/models` |
| `ghcr.io/agentfellows/sandbox-edge` | The edge: a sandbox's only way out | Its own user, with nothing else |
| `ghcr.io/agentfellows/sandbox-<agent>` | One agent, for `opencode`, `pi` and `goose`, with `aw-tool` | The agent's user |
| `ghcr.io/agentfellows/sandbox-base` | What an agent's image needs, without an agent: Linux, Node, git, Python and `aw-tool`. Claude Code's image is built on it, and so can yours be | The agent's user |

Each release pushes all of them, for `linux/amd64` and `linux/arm64`, tagged with its version. The sandbox images are agent-workspace's, built from the commit the release's `aw` is, until agent-workspace publishes its own.

Claude Code is Anthropic's own program and is not open source, so no image here holds it, and a system starts without it. Agents on `opencode`, `pi` and `goose` need nothing more. For the `claude-code` harness there are two ways:

- **Let the start install it.** Set `FELLA_CLAUDE_CODE=on` in `.env`, `sandbox.claudeCode=true` in the chart, or `FELLA_HOST_CLAUDE_CODE=on` on the server for its rented sandbox hosts. The machine that runs agents then pulls `sandbox-base` and builds Claude Code's image on it. The recipe installs one fixed version of Claude Code from npm, so the machine needs to reach `registry.npmjs.org`. When it can't, the start goes on with the other agents ready and says that Claude Code's image could not be made. Compose does this once for each release.
- **Bring an image of your own.** Build one that holds Claude Code and name it `agent-workspace/claude-code:latest` on the machine that runs agents. `sandbox-base` is a good place to start from: it holds everything else the harness needs. The recipe the start uses is [`images/claude-code.Dockerfile`](images/claude-code.Dockerfile), four lines you can copy.

Anthropic's [legal page](https://code.claude.com/docs/en/legal-and-compliance) says what it asks of anyone who runs Claude Code for other people.

The command you give the image chooses the program: `fella-server serve` (the default), `fella-broker serve`, `fella-server migrate`.

To build them on Linux, run these from a checkout that sits beside a checkout of agent-workspace:

```sh
scripts/package.sh x86_64-unknown-linux-gnu ../agent-workspace
scripts/images.sh local
scripts/sandbox-images.sh ../agent-workspace local
```

## Docker Compose

`compose.yaml` runs a whole system on one Linux host with Docker: Postgres, the setup, the broker, the server, and agent-workspace, which starts each agent's sandbox through the host's Docker. It includes `control-plane.yaml` (Postgres, the setup, the broker and the server) and `sandbox-host.yaml` (agent-workspace and the agents' images), which run the two halves on machines of their own: see the guide's [Sandbox hosts](../docs/guide/src/sandbox-hosts.md).

```sh
deploy/init.sh                                 # writes deploy/.env, once
$EDITOR deploy/.env                            # FELLA_ORIGIN, FELLA_MODEL_URL, FELLA_MODEL_KEY
docker compose -f deploy/compose.yaml up -d
docker compose -f deploy/compose.yaml exec -T server cat /data/key   # the project's API key
```

The server listens at `127.0.0.1:7080`. Please put a proxy with TLS in front of it, at the address `FELLA_ORIGIN` names, because people's passkeys belong to that address.

| Setting in `.env` | What it is |
|---|---|
| `FELLA_ORIGIN` | The address people open |
| `FELLA_MODEL_URL`, `FELLA_MODEL_KEY` | The model provider agent-workspace calls, and its key |
| `FELLA_DATA` | Where agent-workspace keeps sessions, on the host |
| `FELLA_VERSION` | The release to run |
| `FELLA_CLAUDE_CODE` | `on` installs Claude Code from npm at start, for agents on the `claude-code` harness. `off` unless you set it |
| `FELLA_SERVICES`, `FELLA_TOOLS_URL` | With sandbox hosts apart: the hosts the server may send its key to, and where their sessions reach the server |
| `FELLA_AW_LISTEN` | Where agent-workspace answers, on loopback only: `127.0.0.1:7171` by default. A sandbox host elsewhere needs a proxy with TLS in front of it |

For a local model, start with `--profile ollama`, set `FELLA_MODEL_URL=http://127.0.0.1:11434` and `FELLA_MODEL_KEY=ollama`, then `docker compose -f deploy/compose.yaml exec ollama ollama pull MODEL`. Then add the model's price, 0, to `$FELLA_DATA/aw/prices.toml`, as `fella init` does.

### What it needs, and why

- **Linux.** Every part uses the host's network: agent-workspace listens for each sandbox's edge on the Docker bridge, which only exists on the host.
- **The Docker socket, given to agent-workspace alone.** agent-workspace starts and stops sandboxes with it, so whoever controls that container controls the host's Docker.
- **`FELLA_DATA` at the same path inside and outside.** Each session's folder is mounted into its sandbox by its path on the host. agent-workspace runs as `FELLA_UID`, which owns it, so that the sandbox can write the workspace.

## Helm

`helm/agentfellows` runs a whole system on Kubernetes 1.29 or later. The server, the broker and agent-workspace share one Pod, beside a Docker of the Pod's own that runs the sandboxes; with `sandbox.apart`, agent-workspace and its Docker run in a Deployment of their own. That is a sandbox host, which the server reaches over HTTPS with a certificate the chart makes.

```sh
helm install af deploy/helm/agentfellows \
  --set origin=https://agents.example.com \
  --set model.url=https://api.anthropic.com --set model.key=$MODEL_KEY
kubectl exec deployment/af -c server -- cat /data/key   # the project's API key
```

The server answers on the Service `af`, port 7080. Serve it at `origin`, with TLS, through your Ingress or proxy.

| Value | What it is |
|---|---|
| `origin` | The address people open |
| `model.url`, `model.key` | The model provider agent-workspace calls, and its key; or `model.existingSecret` |
| `model.prices` | Prices of models agent-workspace doesn't know, such as a local model's 0 |
| `postgres.bundled` | A Postgres in the release, for a trial. For data you keep, set it to `false` and give `postgres.host` and `postgres.existingSecret` |
| `sandbox.pullImages` | Pull the agents' images at start. Without them, only agents with the `talk` harness run |
| `sandbox.claudeCode` | `true` installs Claude Code from npm at start, for agents on the `claude-code` harness. `false` unless you set it |
| `judge.enabled` | The bundled command judge, at the Service `af-judge` port 8080: its first start fetches the model, 5.7 GB, into a volume of its own. `judge.resources` sets its processors and memory, `judge.model` another model |
| `storage.size`, `storage.storageClass` | The volume for the server's and agent-workspace's data |

The chart makes the database's passwords and agent-workspace's key once, in a Secret that it keeps on `helm uninstall`, along with the data's volume.

### What it needs, and why

- **One Pod.** agent-workspace listens on loopback only, until it has TLS, so the server reaches it inside the Pod. Only that Pod writes the volume, so there is one replica, and it is replaced rather than rolled.
- **Privileged Pods** in the namespace, for the Docker sidecar, which runs the sandboxes. The sidecar listens on a socket that only the Pod mounts, so nothing outside the Pod can reach it.
- **Kubernetes 1.29 or later,** for sidecars that start in order: the setup, then Docker, the agents' images, the broker and agent-workspace, then the server.

## On a new server

`install.sh` prepares a Linux server and installs a release's compose file and secrets in `/opt/agentfellows`. `cloud-init.yaml`, which you give as a new server's user data, runs it on the first start, after turning off password logins and turning on daily security updates. The guide's [On a server](../docs/guide/src/server.md) walks through the steps.
