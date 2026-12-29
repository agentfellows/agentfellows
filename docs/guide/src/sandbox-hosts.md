# Add sandbox hosts

A system has two halves. The control plane is the server, the credential broker and Postgres. It holds the API, the console, the keys and the records, and it is always on. The sandboxes are where agents' runs happen, and Agent Workspace starts one for each run. By default both halves run on one machine, but they can also run apart, with the sandboxes on machines of their own. Those machines are called sandbox hosts.

Running them apart helps when:

- the sandboxes need more memory and processors than the control plane, at some hours and not others;
- a sandbox's work shouldn't slow down the API and the console;
- a Kubernetes cluster should run its privileged Docker away from the server's Pod.

## How they reach each other

| From | To | For | Setting |
|---|---|---|---|
| The server | Each sandbox host | Starting, following and stopping sessions, with the host's key | `FELLA_SERVICES` on the server, and a provider profile's `service_url` |
| Each session on a host | The server | Its tools, its inputs and its skills, with its run's own token | `FELLA_TOOLS_URL` on the server |
| Each sandbox host | The model provider | The model's replies | `FELLA_MODEL_URL` on the host |

A session's key stays out of its sandbox, wherever the host is, because the gateway and the edge hold it.

Please use `https://` in both directions: the server sends a host its key, and a session sends the server its run's token. When the server starts, it warns you if:

- a host is named in `FELLA_SERVICES` on another machine, and `FELLA_TOOLS_URL` is still this machine's own address;
- either address is `http://`, unless `FELLA_TOOLS_URL` is a Kubernetes Service's name, on the cluster's own network.

If a host's certificate is signed by an authority of your own rather than a public one, name that authority's certificate in `FELLA_SERVICES_CA` and the server will trust it.

## With Docker Compose

`deploy/compose.yaml` runs both halves on one machine. It includes two files, and you can use them on their own to run the halves apart:

| File | Runs | Where |
|---|---|---|
| `deploy/control-plane.yaml` | Postgres, the setup, the broker and the server | The control plane's machine |
| `deploy/sandbox-host.yaml` | Agent Workspace and the agents' images | Each sandbox host |

On the control plane's machine:

1. Run `deploy/init.sh`, which writes `deploy/.env`.
2. Add the host and the server's own address to `.env`:

   ```sh
   FELLA_SERVICES=FELLA_AW_KEY=https://sandbox-1.example.com
   FELLA_TOOLS_URL=https://agents.example.com/v1/tools
   ```

3. Start it:

   ```sh
   docker compose -f deploy/control-plane.yaml up -d
   ```

On each sandbox host:

1. Run `deploy/init.sh`.
2. In its `deploy/.env`, set `AW_API_KEY` to the control plane's, and set the model provider:

   ```sh
   AW_API_KEY=the control plane's AW_API_KEY
   FELLA_MODEL_URL=https://api.anthropic.com
   FELLA_MODEL_KEY=your model key
   ```

3. Start it:

   ```sh
   docker compose -f deploy/sandbox-host.yaml up -d
   ```

4. Put a proxy with TLS on the host, at the address `FELLA_SERVICES` names. In this compose file Agent Workspace listens on `127.0.0.1:7171`, so the proxy is how the control plane reaches it. [Caddy](https://caddyserver.com) gets the certificate itself:

   ```text
   sandbox-1.example.com {
       reverse_proxy 127.0.0.1:7171
   }
   ```

The server also belongs behind a proxy with TLS, at `FELLA_TOOLS_URL`'s address.

Then give the project a provider profile for the host. Runs on agents with that profile, or on a tier that names it, go to the host:

```ts
await orThrow(
  fella.POST("/v1/profiles", {
    body: {
      name: "Sandbox host 1",
      kind: "compatible",
      service_url: "https://sandbox-1.example.com",
      key_env: "FELLA_AW_KEY",
    },
  }),
);
```

```python
fella.create_profile(
    name="Sandbox host 1",
    kind="compatible",
    service_url="https://sandbox-1.example.com",
    key_env="FELLA_AW_KEY",
)
```

One profile can name several hosts, with `hosts`. Each new run goes to the answering host that has the fewest of the server's runs going, and it stays on that host until it ends. List each host in `FELLA_SERVICES` with the same key, separated by commas:

```sh
FELLA_SERVICES=FELLA_AW_KEY=https://sandbox-1.example.com,FELLA_AW_KEY=https://sandbox-2.example.com
```

```ts
await orThrow(
  fella.PUT("/v1/profiles/{id}", {
    params: { path: { id: profileId } },
    body: {
      name: "Sandbox hosts",
      kind: "compatible",
      service_url: "https://sandbox-1.example.com",
      hosts: ["https://sandbox-1.example.com", "https://sandbox-2.example.com"],
      key_env: "FELLA_AW_KEY",
    },
  }),
);
```

```python
fella.change_profile(
    profile_id,
    body={
        "name": "Sandbox hosts",
        "kind": "compatible",
        "service_url": "https://sandbox-1.example.com",
        "hosts": ["https://sandbox-1.example.com", "https://sandbox-2.example.com"],
        "key_env": "FELLA_AW_KEY",
    },
)
```

A change that leaves `hosts` out keeps the hosts after the first one.

## Set the firewall

| Machine | Takes requests from | Reaches |
|---|---|---|
| The control plane | People, your application, and the sandbox hosts | The sandbox hosts |
| A sandbox host | The control plane alone | The control plane, the model provider, and the addresses its agents may reach |

A host serves one control plane, because its sessions aren't kept apart by project.

## On Kubernetes

Set `sandbox.apart=true`:

```sh
helm install af deploy/helm/agentfellows \
  --set origin=https://agents.example.com \
  --set model.url=https://api.anthropic.com --set model.key=$MODEL_KEY \
  --set sandbox.apart=true
```

The chart then runs Agent Workspace and its Docker in a Deployment of their own, `af-sandboxes`:

- **Over HTTPS.** The chart creates a certificate authority and a certificate for the host's Service, and keeps them in the Secret `af-sandbox-tls` across upgrades. Agent Workspace serves with the certificate, and the server trusts the authority through `FELLA_SERVICES_CA`.
- **Name the host** in your provider profiles as `https://af-sandboxes:7171`.
- **The sessions reach the server back** at its Service, `af`, on the cluster's own network.
- **`sandbox.resources`** sets the host's processors and memory. A NetworkPolicy can keep every caller except the server away from it.

The host's Docker is still privileged. A sandbox host on a machine outside the cluster works as it does with Docker Compose, named in the server's `FELLA_SERVICES`.

## Hosts on demand, on Hetzner Cloud

On [Hetzner Cloud](https://www.hetzner.com/cloud), the server can start sandbox hosts itself when runs are waiting for room, and delete them when they are idle. A quiet system then runs only its control plane.

1. In Hetzner's console, create a project for sandbox hosts alone, and an API token for it with **Read & Write**. Each host's startup data holds its certificate's key and its own keys, and anyone with the project's token can read it. The startup data holds no model key.
2. Set these on the server, and restart it:

   | Variable | What it sets | Default |
   |---|---|---|
   | `FELLA_HETZNER_TOKEN` | The project's API token | None: no pool |
   | `FELLA_HOST_VERSION` | The release of the agent-workspace images each host runs | Required |
   | `FELLA_TOOLS_URL` | The server's `https://` address the hosts reach, ending `/v1/tools`. The hosts call the model at `/v1/model` beside it | Required |
   | `FELLA_HOST_REGISTRY` | Where the images are | `ghcr.io/agentfellows` |
   | `FELLA_HOST_CLAUDE_CODE` | `on` makes each host install Claude Code from npm, for agents on the `claude-code` harness. Our images leave Claude Code out | `off` |
   | `FELLA_HOST_REGISTRY_USER`, `FELLA_HOST_REGISTRY_TOKEN` | For private images: a user and a token that can only read them, such as a GitHub token with `read:packages` alone. Each host signs in, pulls the images, then signs out and removes the token | None: public images |
   | `FELLA_HETZNER_TYPE`, `FELLA_HETZNER_LOCATION` | The server type and location. A type isn't offered everywhere, and may be sold out for a while: the Health page says so, and the pool tries again. `cx23` or `cx33` costs less, where offered | `cpx32`, `fsn1` |
   | `FELLA_HETZNER_SSH_KEYS` | Names of SSH keys in the Hetzner project, separated by commas, put on each host so you can look inside one that doesn't answer: its startup log is `/var/log/cloud-init-output.log`. Without a key, Hetzner mails the project's owner a root password for each host | None |
   | `FELLA_HOSTS_MIN`, `FELLA_HOSTS_MAX` | The hosts kept warm, and the most at once | 0, 3 |
   | `FELLA_HOST_RUNS` | The runs one host takes at once | 4 |
   | `FELLA_POOL_DIR` | Where the server keeps its authority for the hosts' certificates | `~/.fella/pool` |

3. Set the model on `fella-broker`, and restart it. The hosts' model calls go through the server to the broker, which adds the key, so the key stays on the control plane:

   | Variable | What it sets | Default |
   |---|---|---|
   | `FELLA_RELAY_MODEL_KEY` | The model provider's key | None: hosts' model calls are refused |
   | `FELLA_RELAY_MODEL_URL` | The model provider, with Anthropic's Messages API | `https://api.anthropic.com` |

4. Give the project a provider profile whose `service_url` is `pool:hetzner`:

```ts
await orThrow(
  fella.POST("/v1/profiles", {
    body: { name: "Sandbox hosts", kind: "compatible", service_url: "pool:hetzner", key_env: "UNUSED" },
  }),
);
```

```python
fella.create_profile(
    name="Sandbox hosts",
    kind="compatible",
    service_url="pool:hetzner",
    key_env="UNUSED",
)
```

Here is how the pool behaves:

- **Starting.** When a run on the pool is waiting and every host is full, the server starts a host, up to `FELLA_HOSTS_MAX`. This takes about a minute. Until the run starts on the host, its `waiting_for` says `waiting for a sandbox host to start`.
- **Each host** installs Docker, gVisor and Agent Workspace when it first starts, and serves over HTTPS with a certificate that the server's own authority signs for its address. Each host has a key of its own. Hetzner's ordinary servers have no KVM, so sessions run under gVisor.
- **Model calls** go from each host to the server's `/v1/model`, with a second key of the host's own, which stops working when the host is deleted. Only the broker holds the model provider's key, and replies stream back through the server.
- **Stopping.** Hetzner bills a server by the hour started, until it is deleted. So the server deletes an idle host above `FELLA_HOSTS_MIN` in the last 10 minutes of its billed hour, and only when no session is on it.
- **When Hetzner can't give a server,** for lack of capacity or because of a limit, the server tries again after 1, 2, 4 and up to 16 minutes, and the Health page says why.
- **After a restart,** the server finds its hosts by their label, `agentfellows-pool`, and takes them back.
- **The Health page** shows the pool's hosts, ready and starting, and what they have cost.

## What happens when a host stops answering

The server checks on each host about every 15 seconds. The console's Health page lists every host, with the runs going on it.

- A host that doesn't answer gets no new runs while another host of its profile does answer.
- A run stays on the host it started on. When that host hasn't answered for about five minutes, the run ends as `interrupted`, with the host's address in its reason. A host's Pod that restarts loses its runs too.

## Next steps

- Watch each host on the console's Health page, as [health and metrics](health.md) explains.
- Keep sandboxes ready for quick starts with [warm sandboxes](warm-sandboxes.md).
