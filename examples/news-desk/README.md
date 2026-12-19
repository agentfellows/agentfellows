# News desk

An example application on AgentFellows, built with [`@agentfellows/sdk`](../../sdk/) alone ([RFC 0003](../../control-plane/docs/rfcs/0003-the-typescript-sdk-and-the-demo-app.md)). Ada, one agent on a local model, searches the web and drafts a short post. Publishing waits for a person, who approves or declines it with a passkey on the app's page. The page also shows Ada's runs, the drafts and the project's audit log.

```mermaid
sequenceDiagram
    participant P as You (the page)
    participant D as News desk (this app)
    participant S as fella-server
    participant A as Ada (in agent-workspace)
    participant B as fella-broker
    P->>D: Ask for a post
    D->>S: POST /v1/runs
    S->>A: a session, with her tools
    A->>S: web.search
    S->>B: perform, on the run's grant
    A->>S: posts.draft
    S->>D: webhook, signed
    A->>S: posts.publish
    S-->>P: an approval waits
    P->>S: approve, signed by your passkey
    S->>D: posts.publish, signed, with who approved
```

## What it uses

- **One agent, Ada,** with a daily budget of $1, on `qwen3.5:9b` through Ollama: free, and on your own machine.
- **Three tools:** `web.search`, the web connector through Brave Search, with its key kept by `fella-broker`; `posts.draft`, this app's webhook, which keeps the draft; and `posts.publish`, a webhook that needs a person's approval.
- **A person** who joins with a passkey. Only they can give the project the Brave key or decide an approval, so the app's own API key can't do either. The app's key can invite only this first person.
- **The audit log,** where every step is recorded as who did it: the app's key, Ada, the person or the server.

The app is one Node process with no framework and no build step (`src/server.ts`, `src/setup.ts`, `src/tools.ts`), and one page (`public/index.html`, `public/app.ts`, served with their types stripped). On its first start it sets up its project through the API, and later starts leave whatever is already there as it is. Drafts are kept in `.data/drafts.json`.

## Running it

You'll need Docker, Node 24 or later with pnpm, Rust, [Ollama](https://ollama.com) running, and [agent-workspace](https://github.com/agentfellows/agent-workspace) checked out beside this repository and built (`make build image` there). From the repository's root:

```sh
ollama pull qwen3.5:9b
(cd sdk && pnpm install) && (cd examples/news-desk && pnpm install)
cargo run -p fella -- up --foreground -c examples/news-desk/fella.toml
```

[`fella`](../../fella/) starts every process in order, each once the processes it needs answer ([`fella.toml`](fella.toml)): it builds `fella-server` and `fella-broker`, starts the control plane's Postgres in Docker and makes the database `news_desk`, installs the schema, makes the project with `fella-server init --key-file`, which keeps its key in `~/.config/news-desk/key` readable by you alone, and starts the broker, the server, agent-workspace in front of Ollama (`scripts/aw-local.sh`, every local model priced at zero) and the app. `cargo run -p fella -- status -c examples/news-desk/fella.toml` shows each process, and `logs PROCESS` its log. Ctrl-C stops them all, in reverse order, the control plane's Postgres container with them. A later start finds the project and its key and leaves them as they are.

To run the processes yourself instead, run each process's command from `fella.toml` in a terminal of its own, with its `[env]` set.

Open <http://localhost:7090>. Use `localhost` rather than 127.0.0.1, because browsers don't accept passkeys on an IP address. Make a passkey, give Ada web search with a [Brave Search API](https://brave.com/search/api/) key if you have one, and ask for a post. Without the key, Ada's search fails and she writes from what she knows. Her draft appears, then the approval to publish it: approve it with your passkey, and the draft is published, with every step in the audit log.

A small local model doesn't always use its tools: in about one run of four, Ada writes from what she knows without drafting, or tries a tool by the wrong name. If that happens, ask again, or give her a larger model through another provider profile. The app works the same either way.

## Settings

- `FELLA_KEY`, or `FELLA_KEY_FILE`, a file holding it: the project's API key from `fella-server init`. `fella.toml` sets the file.
- `FELLA_URL`: where fella-server answers, `http://127.0.0.1:7080` by default.
- `NEWS_DESK_PORT`: the app's port, `7090` by default; the server's `FELLA_ORIGIN` needs to be `http://localhost:<port>`.
- `NEWS_DESK_AW_URL`: the agent-workspace service, `http://127.0.0.1:7181` by default, and `NEWS_DESK_AW_KEY_ENV`, the variable fella-server reads its key from, `AW_NEWS_DESK_KEY` by default.
- `NEWS_DESK_MODEL`: the model Ada runs on, `qwen3.5:9b` by default. `qwen2.5:7b` answers tool calls with nothing through Ollama, so it can't work her tools.
- `NEWS_DESK_DATA`: where drafts are kept, `.data/drafts.json` by default.

The project is set up once. To change Ada's model or instructions after the first start, revise her settings through the API, or start again on a new database.

## Developing

```sh
pnpm typecheck && pnpm lint
pnpm test   # the webhook tools: signatures, drafts, publishing once
```
