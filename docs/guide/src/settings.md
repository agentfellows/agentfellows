# Configuration

Every AgentFellows program reads its configuration from environment variables. Below you'll find each variable, grouped by the program that reads it.

## Where settings live

A system created by `fella init` keeps its settings in three places in its folder:

| File | What it holds | Read by |
|---|---|---|
| `fella.toml`, under `[env]` | Settings for every process | Every process `fella up` starts |
| `env/<process>`, such as `env/server` | Keys and passwords for that process alone, as `NAME=value` lines. These files hold secrets, so keep them out of version control | The process whose `env_files` names it |
| `app.env` | What an application needs to reach the system | Your application |

Each process gets, in this order, the environment of the shell that ran `fella up`, the `env_files` and `[env]` at the top of `fella.toml`, then its own `env_files` and `env`. A later value replaces an earlier one. After a change, run `fella restart` to apply it.

If you run the programs without fella, set the variables in the environment of each program, as the files in [Run it on a server](server.md) and [Run it on Kubernetes](kubernetes.md) do.

## Your application

`fella init` writes these to `app.env`. The programs don't read them. They tell your application where the system is.

| Variable | What it is |
|---|---|
| `FELLA_URL` | The server's address, for `/v1` |
| `FELLA_KEY_FILE` | A file holding the project's API key, created by `fella-server init`. Your application can read the key from it, as the [SDK](sdk.md#make-a-client) samples do |
| `FELLA_AW_URL` | agent-workspace's address |
| `FELLA_MODEL` | The model the system was made with, such as `claude-sonnet-5-5` |

The examples also accept `FELLA_KEY`, which holds the key itself, in place of `FELLA_KEY_FILE`.

## fella

| Variable | What it sets | Default |
|---|---|---|
| `FELLA_CONFIG` | The system's `fella.toml`, when a command has no `-c FILE` | `fella.toml` in the current folder |
| `FELLA_HOME` | One folder for every system's status and logs, in `state/<name>` and `logs/<name>` | `~/Library/Application Support/fella` and `~/Library/Logs/fella` on macOS; `$XDG_STATE_HOME/fella`, or `~/.local/state/fella`, elsewhere |

### Variables for update steps

`fella update` runs the steps a version's `fella.toml` names under `[update]`. It gives each step these variables, along with the processes' shared variables and `FELLA_CONFIG`:

| Variable | What it is |
|---|---|
| `FELLA_UPDATE_FROM` | The version being left |
| `FELLA_UPDATE_TO` | The version being started |
| `FELLA_UPDATE_OUTCOME` | For the `resume` step only: `updated`, `rolled_back` or `abandoned` |
| `FELLA_UPDATE_ERROR` | For the `resume` step, when the update did not finish: why |

## fella-server

| Variable | What it sets | Default |
|---|---|---|
| `FELLA_DATABASE_URL` | The database | Required |
| `FELLA_OWNER_DATABASE_URL` | The database as its owner, for `migrate` | `FELLA_DATABASE_URL` |
| `FELLA_APP_ROLE` | The database role the server uses | None |
| `FELLA_LISTEN` | The address to answer on | `127.0.0.1:7080` |
| `FELLA_ORIGIN` | Where your pages are served. Passkeys belong to its host name | `http://localhost:7080` |
| `FELLA_PASSKEY_DOMAIN` | The domain passkeys belong to, when people use pages at more than one address: a parent of each, such as `example.com` | The host name of `FELLA_ORIGIN` |
| `FELLA_PASSKEY_ORIGINS` | More addresses where people use their passkeys, such as the console's beside your application's, separated by commas | None |
| `FELLA_CONSOLE` | `off` stops serving the [console](console.md) | On |
| `FELLA_PRIVATE_ADDRESSES` | Applications on this machine or a private network that the server may call, separated by commas | None |
| `FELLA_SERVICES` | The services that run agents, each with the variable that holds its key, as `VARIABLE=URL` separated by commas | None |
| `FELLA_PROVIDER` | The name of the first provider profile, which `fella-server init` makes with the project. `fella init` sets it to the provider you chose | `Local` |
| `FELLA_MODELS` | The models that profile offers, separated by commas, the first being the one a new agent starts with. Later changes are made on the console's Models page | None |
| `FELLA_SERVICES_CA` | A file holding the certificate of an authority of your own that signs [sandbox hosts'](sandbox-hosts.md) certificates, trusted beside the public ones | None |
| `FELLA_TOOLS_URL` | Where a run's session calls the server back, for its tools, inputs and skills. On [sandbox hosts](sandbox-hosts.md) apart from the server, an `https://` address they reach | `http://` and `FELLA_LISTEN`, then `/v1/tools` |
| `FELLA_MAX_RUNS` | Concurrent runs on the server | 16 |
| `FELLA_AGENT_MAX_RUNS` | Concurrent runs for one agent | No limit |
| `FELLA_AGENT_PLACES` | The name `FELLA_AGENT_MAX_RUNS` had before 0.2.0. While it is set, the server doesn't start, and the error names `FELLA_AGENT_MAX_RUNS` | None |
| `FELLA_MIN_FREE_MEMORY` | The percentage of memory that needs to be free to start a run. 0 turns this off | 10 |
| `FELLA_PLUGINS_DIR` | Where plugins are kept | `~/.fella/plugins` |
| `FELLA_OSV_URL` | The [OSV](https://osv.dev) server a plugin's scan looks its libraries up at. `off` looks nothing up | OSV's own server |
| `FELLA_APIS_GURU_URL` | The directory where a service's API description is found by its domain, for [your own services](own-services.md). `off` looks nothing up | APIs.guru's, `https://api.apis.guru/v2` |

### Sandbox hosts on demand

When you set `FELLA_HETZNER_TOKEN`, the server starts [sandbox hosts on Hetzner Cloud](sandbox-hosts.md#hosts-on-demand-on-hetzner-cloud) when runs are waiting for room. The rest of these variables apply only then.

| Variable | What it sets | Default |
|---|---|---|
| `FELLA_HETZNER_TOKEN` | The Hetzner Cloud project's API token | None: no hosts on demand |
| `FELLA_HOST_VERSION` | The release of the agent-workspace images each host runs | Required with a token |
| `FELLA_HOST_REGISTRY` | Where the images are | `ghcr.io/agentfellows` |
| `FELLA_HOST_CLAUDE_CODE` | `on` makes each host install Claude Code from npm, for agents on the `claude-code` harness | `off` |
| `FELLA_HOST_REGISTRY_USER`, `FELLA_HOST_REGISTRY_TOKEN` | For private images: a user and a token that can only read them | None: public images |
| `FELLA_HETZNER_TYPE` | The server type | `cpx32` |
| `FELLA_HETZNER_LOCATION` | The location | `fsn1` |
| `FELLA_HETZNER_IMAGE` | The operating system image | `ubuntu-24.04` |
| `FELLA_HETZNER_SSH_KEYS` | Names of SSH keys in the Hetzner project, separated by commas, put on each host | None |
| `FELLA_HOSTS_MIN`, `FELLA_HOSTS_MAX` | The hosts kept warm, and the most at once | 0, 3 |
| `FELLA_HOST_RUNS` | The runs one host takes at once | 4 |
| `FELLA_POOL_NAME` | The start of each host's name, and the label the server finds its hosts by. Give each server that shares a Hetzner project its own | `agentfellows` |
| `FELLA_POOL_DIR` | Where the server keeps its authority for the hosts' certificates | `~/.fella/pool` |

## fella-broker

| Variable | What it sets | Default |
|---|---|---|
| `FELLA_DATABASE_URL` | The database | Required |
| `FELLA_BROKER_SOCKET` | Where the server reaches the broker. The server reads it too | `~/.fella/broker/broker.sock` |
| `FELLA_SECRETS_STORE` | Where keys are kept: `file`, `keychain` or `google` | `file` |
| `FELLA_SECRETS_FILE` | The file, for `file` | `~/.config/fella/secrets` |
| `FELLA_KEYCHAIN_SERVICE` | The Keychain item's name, for `keychain` | `fella` |
| `FELLA_GOOGLE_PROJECT` | The Google Cloud project, for `google` | None |
| `FELLA_PROGRAMS_DIR` | Where MCP programs are installed | `~/.local/share/fella/programs` |
| `FELLA_PROGRAMS_NEVER` | Paths that MCP programs are never allowed to read, separated by colons | None |
| `FELLA_RELAY_MODEL_KEY` | The model provider's key, for [sandbox hosts'](sandbox-hosts.md) model calls through the server | None: hosts' model calls are refused |
| `FELLA_RELAY_MODEL_URL` | The model provider, with Anthropic's Messages API | `https://api.anthropic.com` |

The broker keeps these to itself, so a program it starts with `fella-broker run` doesn't see them.

## fella-fs

To use a bucket, run `fella-fs s3://bucket/prefix`. A folder needs none of these.

| Variable | What it sets | Default |
|---|---|---|
| `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` | The bucket's key | Required |
| `AWS_REGION` | The bucket's region; `auto` for R2 | `us-east-1` |
| `FELLA_FS_S3_ENDPOINT` | The store's address, for a store other than AWS, such as R2 or MinIO | `https://s3.<region>.amazonaws.com` |

## For tests

These are meant for tests and trials.

| Variable | Read by | What it does |
|---|---|---|
| `FELLA_BRAVE_URL`, `FELLA_DEEPSEEK_URL` | fella-broker | Send the `web` connector's searches to a stand-in for Brave or DeepSeek |
| `FELLA_HETZNER_API` | fella-server | Send the pool's calls to a stand-in for Hetzner Cloud's API |
| `FELLA_TEST_FAST` | fella | Makes the pauses between a process's restarts a hundredth as long |

## Project settings

`GET /v1/settings` answers with a project's settings as one document: woken work, rules, memory, models and connections. The document holds no keys.

## Next steps

- See every command each program takes in [Commands](commands.md).
- Keep the settings' secrets in the right store with [Connect outside services](credentials.md#choose-where-keys-are-kept).
