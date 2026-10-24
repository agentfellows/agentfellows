# News desk

An example application on AgentFellows, built with [`@agentfellows/sdk`](../../sdk/) alone ([RFC 0003](../../control-plane/docs/rfcs/0003-the-typescript-sdk-and-the-demo-app.md)). Ada, one agent on a local model, searches the web and drafts a short post. Publishing it waits for a person, who approves or declines it with a passkey on the app's page. The page also shows Ada's runs, the drafts and the project's audit log.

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
    S-->>P: a proposal waits
    P->>S: approve, signed by your passkey
    S->>D: posts.publish, signed, with who approved
```

## What it uses

- **One agent, Ada,** with a daily budget of $1, on `qwen3.5:9b` through Ollama: free, and on your own machine.
- **Three tools:** `web.search`, the web connector through Brave Search, with its key kept by `fella-broker`; `posts.draft`, this app's webhook, which keeps the draft; and `posts.publish`, a webhook that needs a person's approval.
- **A person** who joins with a passkey. Only they can give the project the Brave key or decide a proposal; the app's own API key cannot.
- **The audit log,** where every step is recorded as who did it: the app's key, Ada, the person or the server.

The app is one Node process with no framework and no build step (`src/server.ts`, `src/setup.ts`, `src/tools.ts`), and one page (`public/index.html`, `public/app.ts`, served with their types stripped). It sets up its project through the API on its first start, and does nothing again that is already there. Drafts are kept in `.data/drafts.json`.

## Running it

You need Docker, Node 24 or later with pnpm, Rust, [Ollama](https://ollama.com), and [agent-workspace](https://github.com/kannandreams/agent-workspace) built (`make build image` there). From the repository's root, each step in a terminal of its own. The server, the broker and `migrate` all need the database's address, so in each of those terminals first:

```sh
export FELLA_DATABASE_URL=postgres://postgres:postgres@127.0.0.1:5439/news_desk
```

1. **The model:**

   ```sh
   ollama pull qwen3.5:9b
   ```

2. **Postgres and the server's schema:**

   ```sh
   (cd control-plane && docker compose up -d --wait)
   docker compose -f control-plane/compose.yaml exec postgres createdb -U postgres news_desk
   cargo build -p agentfellows-server
   ./target/debug/fella-server migrate
   ./target/debug/fella-server init "News desk"   # prints the project's first key, af_..., once
   ```

3. **agent-workspace in front of Ollama,** on port 7181, with a key of your choosing and every local model priced at zero:

   ```sh
   AW_API_KEY=news-desk-dev examples/news-desk/scripts/aw-local.sh
   ```

4. **The broker,** the only program that reads the Brave key:

   ```sh
   ./target/debug/fella-broker serve
   ```

5. **The server,** with people's passkeys belonging to the app's page, and the key agent-workspace takes:

   ```sh
   FELLA_ORIGIN=http://localhost:7090 AW_NEWS_DESK_KEY=news-desk-dev ./target/debug/fella-server serve
   ```

6. **The app:**

   ```sh
   (cd sdk && pnpm install)
   cd examples/news-desk && pnpm install
   FELLA_KEY=af_... pnpm demo
   ```

Open <http://localhost:7090> (localhost, not 127.0.0.1: browsers refuse passkeys on an IP address). Make a passkey, give Ada web search with a [Brave Search API](https://brave.com/search/api/) key if you have one, and ask for a post. Without the key, Ada's search fails and she writes from what she knows. Her draft appears, then the proposal to publish it: approve it with your passkey, and the draft is published, with every step in the audit log.

A small local model does not always use its tools: in about one run of four, Ada writes from what she knows without drafting, or tries a tool by the wrong name. Ask again, or give her a larger model through another provider profile: the app is the same.

## Settings

- `FELLA_KEY` (required): the project's API key from `fella-server init`.
- `FELLA_URL`: where fella-server answers, `http://127.0.0.1:7080` by default.
- `NEWS_DESK_PORT`: the app's port, `7090` by default; the server's `FELLA_ORIGIN` must be `http://localhost:<port>`.
- `NEWS_DESK_AW_URL`: the agent-workspace service, `http://127.0.0.1:7181` by default, and `NEWS_DESK_AW_KEY_ENV`, the variable fella-server reads its key from, `AW_NEWS_DESK_KEY` by default.
- `NEWS_DESK_MODEL`: the model Ada runs on, `qwen3.5:9b` by default. `qwen2.5:7b` answers tool calls with nothing through Ollama, so it cannot work her tools.
- `NEWS_DESK_DATA`: where drafts are kept, `.data/drafts.json` by default.

The project is set up once: to change Ada's model or instructions after the first start, revise her settings through the API, or start again on a new database.

## Developing

```sh
pnpm typecheck && pnpm lint
pnpm test   # the webhook tools: signatures, drafts, publishing once
```
