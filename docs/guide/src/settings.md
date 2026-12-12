# Settings

A system made by `fella init` has these set. Change the ones for every part under `[env]` in `fella.toml`, and those with keys in the `env` folder. Then restart.

## Server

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
| `FELLA_HETZNER_TOKEN` | A Hetzner Cloud token: the server starts [sandbox hosts on demand](sandbox-hosts.md#hosts-on-demand-on-hetzner-cloud), with the settings that page lists | None |
| `FELLA_SERVICES_CA` | A file holding the certificate of an authority of your own that signs [sandbox hosts'](sandbox-hosts.md) certificates, trusted beside the public ones | None |
| `FELLA_TOOLS_URL` | Where a run's session calls the server back, for its tools, inputs and skills. On [sandbox hosts](sandbox-hosts.md) apart from the server, an `https://` address they reach | `http://` and `FELLA_LISTEN`, then `/v1/tools` |
| `FELLA_MAX_RUNS` | Concurrent runs on the server | 16 |
| `FELLA_AGENT_PLACES` | Concurrent runs for one agent | No limit |
| `FELLA_MIN_FREE_MEMORY` | The percentage of memory that must be free to start a run. 0 turns this off | 10 |
| `FELLA_PLUGINS_DIR` | Where plugins are kept | `~/.fella/plugins` |

## Broker

| Variable | What it sets | Default |
|---|---|---|
| `FELLA_BROKER_SOCKET` | Where the server reaches the broker | `~/.fella/broker/broker.sock` |
| `FELLA_SECRETS_STORE` | Where keys are kept: `file`, `keychain` or `google` | `file` |
| `FELLA_SECRETS_FILE` | The file, for `file` | `~/.config/fella/secrets` |
| `FELLA_KEYCHAIN_SERVICE` | The Keychain item's name, for `keychain` | `fella` |
| `FELLA_GOOGLE_PROJECT` | The Google Cloud project, for `google` | None |
| `FELLA_PROGRAMS_NEVER` | Paths that MCP programs may never read, separated by colons | None |

## Project settings

`GET /v1/settings` answers a project's settings as one document: woken work, rules, memory, models and connections. It holds no keys.
