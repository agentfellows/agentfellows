# Run it on a server

A whole system can run on one Linux server with Docker Compose: Postgres, the server, the credential broker and Agent Workspace, which runs each coding agent in a sandbox through the server's Docker. A virtual machine from any provider works, and so does a machine of your own.

## Choose a size

| Agents | CPU | Memory | Disk |
|---|---|---|---|
| Talk agents only | 1 vCPU | 1 GB | 10 GB |
| Coding agents in sandboxes | 2 vCPU | 4 GB | 40 GB |

Add about 1 GB of memory for each coding run that goes on at the same time. A local model through Ollama needs its own memory on top of that: about 1.5 GB for a 1.7B model and 8 GB for a 7B one.

| Provider | A server of 2 vCPU and 4 GB |
|---|---|
| Hetzner | CX23, or CPX22 |
| DigitalOcean | Basic Droplet, 4 GB |
| AWS | t3.medium, or Lightsail 4 GB |
| Google Cloud | e2-medium |

Ubuntu 24.04 or later, or Debian 12 or later, will do.

## Create the server

1. At your provider, create a firewall that allows TCP 22 in and nothing else. Hetzner calls it a Cloud Firewall, AWS a security group, DigitalOcean a Cloud Firewall and Google Cloud a VPC firewall rule.
2. Create the server with your SSH key and that firewall.
3. Paste [`deploy/cloud-init.yaml`](https://github.com/agentfellows/agentfellows/blob/main/deploy/cloud-init.yaml) into the server's user data field. Hetzner and DigitalOcean call it Cloud config or User data, AWS calls it User data, and Google Cloud uses the `user-data` metadata key.

On its first start the server turns off password logins, installs security updates every day and runs `install.sh`. The log is `/var/log/agentfellows-install.log`.

If the server already exists, you can run `install.sh` yourself, as root:

```sh
curl -fsSL https://raw.githubusercontent.com/agentfellows/agentfellows/main/deploy/install.sh | sh
```

`install.sh` installs Docker if the server has none, adds 2 GB of swap to a server with less than 6 GB of memory, puts the release's compose files and `init.sh` in `/opt/agentfellows/deploy`, and creates the system's secrets in `deploy/.env`, readable by root alone. If you run it again, it keeps that `.env`.

| Setting | What it does |
|---|---|
| `FELLA_VERSION` | The release to install. The latest, when not set |
| `FELLA_INSTALL_DIR` | Where the files go, `/opt/agentfellows` by default |
| `FELLA_DATA` | Where Agent Workspace keeps sessions, `/var/lib/agentfellows` by default |
| `FELLA_ORIGIN` | The address people use, `http://localhost:7080` by default. See [Choose the console's address](console-access.md#choose-the-consoles-address) |

## Choose the model

Set the model provider in `/opt/agentfellows/deploy/.env`:

| Provider | `FELLA_MODEL_URL` | `FELLA_MODEL_KEY` |
|---|---|---|
| Anthropic | `https://api.anthropic.com` | Your API key |
| DeepSeek | `https://api.deepseek.com/anthropic` | Your API key |
| Ollama on this server | `http://127.0.0.1:11434` | `ollama` |

For Ollama, start with `--profile ollama`, pull a model, and give it a price of 0 in `/var/lib/agentfellows/aw/prices.toml`:

```toml
[[model]]
prefix = "qwen3"
input = 0
output = 0
cache_read = 0
cache_write_5m = 0
cache_write_1h = 0
```

## Start it

```sh
cd /opt/agentfellows/deploy
docker compose up -d                       # or: docker compose --profile ollama up -d
docker compose exec ollama ollama pull qwen3:1.7b   # with Ollama
docker compose exec -T server cat /data/key         # the project's API key
```

The first start pulls the agents' images, about 4 GB. Claude Code is Anthropic's own program, so our images leave it out. To use the `claude-code` harness, set `FELLA_CLAUDE_CODE=on` in `.env` before you start: the start then installs Claude Code from npm, and the server needs to reach `registry.npmjs.org` for that. [Choose a harness](agents.md#choose-a-harness) says more.

Next, invite yourself to the [console](console.md):

```sh
docker compose exec server fella-server invite "Your name"
```

It prints a link that you can open once, within 24 hours, to create your passkey.

## Reach it

The server listens on `127.0.0.1:7080`, on the server itself. From your computer you can reach it through SSH:

```sh
ssh -N -L 7080:127.0.0.1:7080 root@SERVER
```

Your application and the SDK then use `http://localhost:7080`, the address `FELLA_ORIGIN` names. People's passkeys belong to that address.

If you want an address of its own, set `FELLA_ORIGIN` to it, such as `https://agents.example.com`, and put a proxy with TLS, such as Caddy, in front of `127.0.0.1:7080`. Then open TCP 443 in the firewall.

## What listens

```sh
ss -lnt
```

Only port 22 listens on every address. The server, Agent Workspace, Postgres and Ollama listen on `127.0.0.1`, and Agent Workspace's gateway listens on the Docker bridge, where the sandboxes reach it.

A firewall on the server itself, such as `ufw`, blocks the sandboxes' traffic to the gateway. A coding run then can't reach a model and ends at its time limit. If you use one, allow the Docker bridges in:

```sh
ufw allow in on docker0
ufw allow in on br-+
```

## Commands

```sh
cd /opt/agentfellows/deploy
docker compose ps
docker compose logs server
docker compose pull && docker compose up -d   # after changing FELLA_VERSION
docker compose down                           # stops it, and keeps all data
```

When you want to remove the system, these commands delete it together with its data:

```sh
docker compose down --volumes
rm -r /opt/agentfellows /var/lib/agentfellows
```

## Next steps

- Invite your team in [Give people access](console-access.md).
- Run sandboxes on more machines with [sandbox hosts](sandbox-hosts.md).
- Keep a copy of your data with [Back up and update](updating.md).
