# Sandbox hosts

A system has two halves. The control plane is the server, the credential broker and Postgres: it holds the API, the console, the keys and the records, and it is always on. The sandboxes are where agents' runs happen: Agent Workspace starts one for each run. By default both halves run on one machine. They can run apart, the sandboxes on machines of their own, called sandbox hosts.

Run them apart when:

- the sandboxes need more memory and processors than the control plane, at some hours and not others;
- a sandbox's work should not slow the API and the console;
- a Kubernetes cluster should run its privileged Docker away from the server's Pod.

## How they reach each other

| From | To | For | Setting |
|---|---|---|---|
| The server | Each sandbox host | Starting, following and stopping sessions, with the host's key | `FELLA_SERVICES` on the server, and a provider profile's `service_url` |
| Each session on a host | The server | Its tools, its inputs and its skills, with its run's own token | `FELLA_TOOLS_URL` on the server |
| Each sandbox host | The model provider | The model's replies | `AF_MODEL_URL` on the host |

A session's key never enters its sandbox, wherever the host is: the gateway and the edge hold it.

Use `https://` both ways. The server sends a host its key, and a session sends the server its run's token. The server warns when it starts if:

- a host is named in `FELLA_SERVICES` on another machine, and `FELLA_TOOLS_URL` is still this machine's own address;
- either address is `http://`, unless `FELLA_TOOLS_URL` is a Kubernetes Service's name, on the cluster's own network.

A host whose certificate is signed by an authority of your own, rather than a public one, is trusted by naming that authority's certificate in `FELLA_SERVICES_CA`.

## With Docker Compose

`deploy/compose.yaml` runs both halves on one machine. It includes two files, which run the halves apart:

| File | Runs | Where |
|---|---|---|
| `deploy/control-plane.yaml` | Postgres, the setup, the broker and the server | The control plane's machine |
| `deploy/sandbox-host.yaml` | Agent Workspace and the agents' images | Each sandbox host |

On the control plane's machine:

1. Run `deploy/init.sh`, which writes `deploy/.env`.
2. Add the host and the server's own address to `.env`:

   ```sh
   AF_SERVICES=FELLA_AW_KEY=https://sandbox-1.example.com
   AF_TOOLS_URL=https://agents.example.com/v1/tools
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
   AF_MODEL_URL=https://api.anthropic.com
   AF_MODEL_KEY=your model key
   ```

3. Start it:

   ```sh
   docker compose -f deploy/sandbox-host.yaml up -d
   ```

4. Put a proxy with TLS on the host, at the address `AF_SERVICES` names. In this compose file Agent Workspace listens on `127.0.0.1:7171`, so the proxy is how the control plane reaches it. With [Caddy](https://caddyserver.com), which gets the certificate itself:

   ```text
   sandbox-1.example.com {
       reverse_proxy 127.0.0.1:7171
   }
   ```

Put the server behind a proxy with TLS too, at `AF_TOOLS_URL`'s address.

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

One profile can name several hosts, with `hosts`. Each new run goes to the one answering with the fewest of the server's runs going, and stays on it to the end. List each in `AF_SERVICES` with the same key, separated by commas:

```sh
AF_SERVICES=FELLA_AW_KEY=https://sandbox-1.example.com,FELLA_AW_KEY=https://sandbox-2.example.com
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

A change that leaves `hosts` out keeps the hosts after the first.

## The firewall

| Machine | Takes requests from | Reaches |
|---|---|---|
| The control plane | People, your application, and the sandbox hosts | The sandbox hosts |
| A sandbox host | The control plane alone | The control plane, the model provider, and the addresses its agents may reach |

A host serves one control plane: its sessions are not kept apart by project.

## On Kubernetes

Set `sandbox.apart=true`:

```sh
helm install af deploy/helm/agentfellows \
  --set origin=https://agents.example.com \
  --set model.url=https://api.anthropic.com --set model.key=$MODEL_KEY \
  --set sandbox.apart=true
```

The chart then runs Agent Workspace and its Docker in a Deployment of their own, `af-sandboxes`:

- **Over HTTPS.** The chart makes a certificate authority and a certificate for the host's Service, kept in the Secret `af-sandbox-tls` across upgrades. Agent Workspace serves with the certificate, and the server trusts the authority through `FELLA_SERVICES_CA`.
- **Name the host** in your provider profiles as `https://af-sandboxes:7171`.
- **The sessions reach the server back** at its Service, `af`, on the cluster's own network.
- **`sandbox.resources`** sets the host's processors and memory. A NetworkPolicy can keep every caller but the server away from it.

The host's Docker is still privileged. A sandbox host on a machine outside the cluster works as with Docker Compose, named in the server's `FELLA_SERVICES`.

## When a host stops answering

The server asks each host how it is about every 15 seconds. The console's Health page lists each one, with the runs going on it.

- A host that does not answer gets no new runs while another of its profile's does.
- A run stays on the host it started on. When its host has not answered for about five minutes, the run ends `lost`, with the host's address in its reason. A host's Pod that restarts loses its runs too.
