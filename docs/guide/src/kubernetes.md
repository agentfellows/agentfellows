# Run it on Kubernetes

The Helm chart in `deploy/helm/agentfellows` runs a whole system on Kubernetes 1.29 or later. The server, the credential broker and Agent Workspace share one Pod, next to a Docker of the Pod's own that runs the sandboxes. If you set `sandbox.apart`, Agent Workspace and its Docker run in a separate Deployment that the server reaches over HTTPS. [Sandbox hosts](sandbox-hosts.md#on-kubernetes) describes that setup.

## What you need

- Kubernetes 1.29 or later.
- Permission to run privileged Pods in the namespace, because the Docker that runs the sandboxes needs it.
- A storage class for two volumes: one for the system's data and one for the bundled Postgres.

## Install it

From a checkout of the repository:

```sh
helm install af deploy/helm/agentfellows \
  --set origin=https://agents.example.com \
  --set model.url=https://api.anthropic.com --set model.key=$MODEL_KEY
kubectl rollout status deployment/af
kubectl exec deployment/af -c server -- cat /data/key   # the project's API key
```

The first start pulls the agents' images, about 4 GB, so it takes a few minutes. Claude Code is Anthropic's own program, so our images leave it out. To use the `claude-code` harness, add `--set sandbox.claudeCode=true`: the start then installs Claude Code from npm, and the cluster needs to reach `registry.npmjs.org` for that. [Choose a harness](agents.md#choose-a-harness) says more.

The server answers on the Service `af`, port 7080. Please serve it at `origin`, with TLS, through your Ingress or proxy. People's passkeys belong to that address, so it needs to be the one they use.

## Set the chart's values

| Value | What it is |
|---|---|
| `origin` | The address people use. See [Choose the console's address](console-access.md#choose-the-consoles-address) |
| `model.url`, `model.key` | The model provider Agent Workspace calls, and its key. You can use `model.existingSecret` instead, a Secret that holds the key under `model-key` |
| `model.prices` | Prices for models Agent Workspace doesn't know, such as 0 for a local model |
| `postgres.bundled` | A Postgres inside the release, handy for a trial. For data you want to keep, set it to `false` and give `postgres.host` and `postgres.existingSecret` |
| `sandbox.pullImages` | Pull the agents' images at start. Without the images, only talk agents run |
| `sandbox.claudeCode` | `true` installs Claude Code from npm at start, for agents on the `claude-code` harness. It is `false` unless you set it |
| `sandbox.apart` | Run Agent Workspace and its Docker in a Deployment of their own, a [sandbox host](sandbox-hosts.md#on-kubernetes), reached over HTTPS with a certificate the chart makes. `sandbox.resources` sets its processors and memory |
| `judge.enabled` | Run the [bundled command judge](command-rules.md#run-the-bundled-judge) in the cluster, at the Service `af-judge`, port 8080. Its first start fetches the model, 5.7 GB, into a volume of its own, which `helm uninstall` keeps. It asks for 2 processors and 7 GB of memory, and `judge.resources` changes that |
| `storage.size`, `storage.storageClass` | The volume for the system's data |

The chart creates the database's passwords and Agent Workspace's key once, in a Secret. `helm uninstall` keeps that Secret and the data's volume, so a reinstall finds your data where you left it.

## How it runs: one replica

The Pod runs as a single replica. An upgrade replaces it rather than rolling it, because the volume is written by one Pod at a time.

## Keep files in a bucket

A project on Kubernetes keeps its files [in a bucket](files.md#keep-files-in-a-bucket), such as Cloudflare R2 or S3, since a folder in the Pod would be lost when the Pod is replaced. A person chooses the bucket once, from the console's Files page or through the API.

## Next steps

- Run sandboxes apart from the server with [sandbox hosts](sandbox-hosts.md#on-kubernetes).
- Probe and scrape the server with [health and metrics](health.md).
- Invite your team in [Give people access](console-access.md).
