# On Kubernetes

The Helm chart in `deploy/helm/agentfellows` runs a whole system on Kubernetes 1.29 or later. The server, the credential broker and Agent Workspace share one Pod, beside a Docker of the Pod's own that runs the sandboxes. With `sandbox.apart`, Agent Workspace and its Docker run in a Deployment of their own, reached over HTTPS: see [sandbox hosts](sandbox-hosts.md#on-kubernetes).

## What it needs

- Kubernetes 1.29 or later.
- Privileged Pods in the namespace, for the Docker that runs the sandboxes.
- A storage class for two volumes: the system's data, and the bundled Postgres's.

## Install

From a checkout of the repository:

```sh
helm install af deploy/helm/agentfellows \
  --set origin=https://agents.example.com \
  --set model.url=https://api.anthropic.com --set model.key=$MODEL_KEY
kubectl rollout status deployment/af
kubectl exec deployment/af -c server -- cat /data/key   # the project's API key
```

The first start pulls the agents' images, about 4 GB, and takes a few minutes.

The server answers on the Service `af`, port 7080. Serve it at `origin`, with TLS, through your Ingress or proxy. People's passkeys belong to that address.

## Values

| Value | What it is |
|---|---|
| `origin` | The address people use. See [choosing the console's address](console.md#choosing-the-consoles-address) |
| `model.url`, `model.key` | The model provider Agent Workspace calls, and its key. Or `model.existingSecret`, a Secret holding the key under `model-key` |
| `model.prices` | Prices of models Agent Workspace does not know, such as a local model's 0 |
| `postgres.bundled` | A Postgres in the release, for a trial. For data you keep, set it to `false` and give `postgres.host` and `postgres.existingSecret` |
| `sandbox.pullImages` | Pull the agents' images at start. Without them only talk agents run |
| `sandbox.apart` | Run Agent Workspace and its Docker in a Deployment of their own, a [sandbox host](sandbox-hosts.md#on-kubernetes), reached over HTTPS with a certificate the chart makes. `sandbox.resources` sets its processors and memory |
| `judge.enabled` | Run the [bundled command judge](agents.md#the-bundled-judge) in the cluster, at the Service `af-judge`, port 8080. Its first start fetches the model, 5.7 GB, into a volume of its own, kept on `helm uninstall`. It asks for 2 processors and 7 GB of memory; `judge.resources` changes that |
| `storage.size`, `storage.storageClass` | The volume for the system's data |

The chart makes the database's passwords and Agent Workspace's key once, in a Secret. `helm uninstall` keeps that Secret and the data's volume.

## One replica

The Pod runs once and is replaced on an upgrade, never rolled: its volume is written by one Pod at a time.

## Files

A project on Kubernetes keeps its files [in a bucket](files.md#in-a-bucket), such as Cloudflare R2 or S3: a folder in the Pod would be lost when it is replaced. A person chooses the bucket once, from the console's Files page or the API.
