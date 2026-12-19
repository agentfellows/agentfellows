# Support desk

An example application on AgentFellows in Python, built with [`agentfellows`](../../sdk-python/) alone ([RFC 0063](../../control-plane/docs/rfcs/0063-the-python-sdk.md)). One agent on a local model triages a support ticket: it reads the ticket and its order, drafts the reply, and asks for a refund when one is due. The refund waits for a person, who approves or declines it with a passkey on the app's page. The page also shows the agent's runs and the project's audit log. The TypeScript example is the [news desk](../news-desk/).

```mermaid
sequenceDiagram
    participant P as You (the page)
    participant D as Support desk (this app)
    participant S as fella-server
    participant A as The agent
    P->>D: Give ticket 4177 to the agent
    D->>S: request_run, labelled ticket:4177
    S->>A: a run, with its tools
    A->>S: tickets.read
    S->>D: webhook, signed
    A->>S: refunds.issue
    S-->>P: an approval waits
    A->>S: replies.draft
    S->>D: webhook, signed
    P->>S: approve, signed by your passkey
    S->>D: refunds.issue, signed, with who approved
```

## What it uses

- **One agent, Support triage,** with a daily budget of $1, on `qwen3.5:9b` through Ollama: free, and on your own machine. It runs on the `talk` harness, which calls tools and needs no sandbox.
- **Three tools,** each a webhook of this app, checked for the server's signature with `verify_webhook`:
  - `tickets.read` answers a ticket and its order;
  - `replies.draft` keeps the reply, for a person to send;
  - `refunds.issue` refunds an order, and needs a person's approval.
- **A person** who joins with a passkey and keeps their recovery codes. Only they can decide a refund, so the app's own API key can't.
- **Labels:** each run carries `ticket:<number>`, which is how the page finds a ticket's run.
- **The audit log,** where every step is recorded as who did it: the app's key, the agent, the person or the server.

| File | What it is |
|---|---|
| `app.py` | The Starlette app: the webhook tools' address, the page, and the routes the page calls |
| `project.py` | The project, set up through the API on the first start: the agent, its tools and settings |
| `tools.py` | The three tools, and the file their work is kept in |
| `tickets.json` | Three tickets to try |
| `public/` | The page, in plain JavaScript: `app.js`, and `passkeys.js` for the browser's half of a passkey |

The app uses `AsyncClient` throughout. On its first start it sets up its project, and later starts leave whatever is already there as it is.

## Running it

You'll need Docker, Rust, [uv](https://docs.astral.sh/uv/), [Ollama](https://ollama.com) running, and [agent-workspace](https://github.com/agentfellows/agent-workspace) checked out beside this repository and built (`make build` there). From the repository's root:

```sh
ollama pull qwen3.5:9b
cargo run -p fella -- up --foreground -c examples/support-desk/fella.toml
```

[`fella`](../../fella/) starts every process in order ([`fella.toml`](fella.toml)):

1. It builds `fella-server`.
2. It starts the control plane's Postgres in Docker and makes the database `support_desk`.
3. It installs the schema and makes the project. The project's key is kept in `~/.config/support-desk/key`, readable by you alone.
4. It starts the server, agent-workspace in front of Ollama (`scripts/aw-local.sh`, every local model priced at zero) and the app.

Ctrl-C stops them all. A later start finds the project and its key and leaves them as they are. To run the processes yourself, run each process's command from `fella.toml` in a terminal of its own, with its `[env]` set.

Open <http://localhost:7091>. Browsers don't accept passkeys on an IP address, so use `localhost`. Then:

1. Make a passkey, and keep the recovery codes.
2. Give a ticket to the agent. In about half a minute its reply appears, with a refund to decide where one is due: the ticket charged twice and the cracked kettle ask for one, the late parcel doesn't.
3. Approve or decline the refund with your passkey. An approved one is paid once, with who approved it.

Every step is in the audit log at the foot of the page.

A small local model doesn't always use its tools well. It may ask for the same refund twice: the page shows one, and `refunds.issue` pays once. You can give the agent a larger model through another provider profile, and the app works the same.

## Settings

| Setting | What it is | Default |
|---|---|---|
| `FELLA_KEY`, or `FELLA_KEY_FILE` | The project's API key from `fella-server init`, or a file holding it. `fella.toml` sets the file | None |
| `FELLA_URL` | Where fella-server answers | `http://127.0.0.1:7080` |
| `SUPPORT_DESK_PORT` | The app's port. The server's `FELLA_ORIGIN` needs to be `http://localhost:<port>` | `7091` |
| `SUPPORT_DESK_AW_URL` | The agent-workspace service | `http://127.0.0.1:7181` |
| `SUPPORT_DESK_AW_KEY_ENV` | The variable fella-server reads that service's key from | `AW_SUPPORT_DESK_KEY` |
| `SUPPORT_DESK_MODEL` | The model the agent runs on | `qwen3.5:9b` |
| `SUPPORT_DESK_DATA` | Where replies and refunds are kept | `.data/work.json` |

The project is set up once. To change the agent's model or instructions after the first start, revise its settings through the API or the [console](../../docs/guide/src/console.md), or start again on a new database.

## Developing

```sh
uv sync
uv run ruff check . && uv run ruff format --check .
uv run pyright   # strict
uv run pytest    # the webhook tools: signatures, a reply kept, a refund paid once
```
