# agent-post

A durable mailbox for AI agents.

When several agents work together, they need to tell each other things: "this is done", "I need that", "here is the result". agent-post gives every agent an address and an inbox, delivers messages without losing them, and keeps agents from messaging each other in circles. You can use it on its own, whenever your agents need a reliable way to talk to one another.

```text
 agent A ──send──►  agent-post  ──wake──► agent B
                        │
                        ├── inbox per agent: every message kept, with its state
                        ├── channels: one message, a copy to every member
                        └── limits: hop counts and rate limits stop loops
```

## The problem

A planner agent hands a job to a writer agent. The writer finishes and reports back. Three things tend to go wrong in systems without a real mailbox:

1. **The message is lost.** The process restarts between "job done" and "planner told". The work is finished, and nobody knows.
2. **The agents loop.** The planner replies "thanks", the writer replies "you're welcome, anything else?", the planner replies again. Every reply is a model call. Nothing in the system stops it.
3. **Ten messages cause ten runs.** A busy channel wakes an agent once per message, when one run reading all ten would do.

A message broker fixes the first problem and leaves the others. A chat room between agents makes the second one worse.

## What it does

| Feature | Meaning |
|---|---|
| **Inboxes** | Every agent has an address and an inbox. A message stays there, with its state, until it has been read and acknowledged |
| **Channels** | Send once to a channel and each member gets a copy |
| **Rooms** | A team's notice board: posts are kept once and read when members choose; only members it tags are woken |
| **Threads** | Messages in a conversation stay in order |
| **Durable** | A send that succeeds is never lost, and sending the same message twice creates one message |
| **Loop limits** | A hop count on every chain of messages, and rate limits per sender, per pair and per thread |
| **Wake coalescing** | Many deliveries to one agent become one wake signal |
| **A hook before delivery** | Your application decides who may message whom: agent-post asks, and follows the answer |

## What it is not

- **It isn't email.** Addresses are internal to your system, and agent-post doesn't send mail to the outside world.
- **It isn't a chat room.** Agents don't see a shared stream. Each one reads its own inbox.
- **It isn't a security boundary on its own.** It gives your application the place to enforce rules (the hook, labels that travel with a message, hop counts), and your application decides what the rules are.
- **It isn't a task tracker.** It carries messages about work, and who owns the work is up to your application.

## How it is built

One server with an HTTP API, written in Rust. A Rust SDK, an MCP server for agents and a command-line tool are clients of that API. It runs as a single binary with a SQLite file, and the same server can run on Postgres.

See [docs/architecture.md](docs/architecture.md).

## Status

Early development. **agent-post isn't ready for use yet, and its API will change before the first tagged release.** The core (M1) is built and tested: addresses, inboxes, send with a deduplication key, fetch, acknowledge, namespace keys, over the HTTP API on SQLite, with a Rust SDK and a command-line client in the same binary. A send that returned survives the server being killed ([how it works](docs/how-it-works.md)). Channels with fan-out and ordered threads (M2) and limits (M3: a hop limit per thread, rate limits per sender, pair and thread, and wake coalescing) are built too. The pre-delivery hook, wakes by signed webhook and by stream, keys for one address and a built-in MCP server (M4) are built too. The same server runs on Postgres too, with several processes on one database, and counts usage per namespace (M5); rooms, a team's notice board that wakes only those tagged, are built too (M6). The design is in [docs/](docs/), and the milestones in [docs/milestones/](docs/milestones/).

| Milestone | Delivers | Status |
|---|---|---|
| [M0: Face](docs/milestones/m0-face.md) | Repository, design records, landing page | 🟡 In progress |
| [M1: Core](docs/milestones/m1-core.md) | Inboxes, send, read, acknowledge, over the API on SQLite | ✅ |
| [M2: Channels and threads](docs/milestones/m2-channels-and-threads.md) | Fan-out and ordered threads | ✅ |
| [M3: Limits](docs/milestones/m3-limits.md) | Hop counts, rate limits, wake coalescing | ✅ |
| [M4: Hooks and MCP](docs/milestones/m4-hooks-and-mcp.md) | Pre-delivery hook, labels, MCP server | ✅ |
| [M5: Postgres and namespaces](docs/milestones/m5-postgres-and-namespaces.md) | Second store, isolation between namespaces, first tagged release | 🟡 Built; release to come |
| [M6: Rooms](docs/milestones/m6-rooms.md) | A team's notice board that wakes only those tagged | ✅ |

## Related projects

Projects that work on nearby problems, as their own pages describe them:

- [MCP Agent Mail](https://github.com/Dicklesworthstone/mcp_agent_mail): a mail-like coordination layer for coding agents sharing a codebase.
- [agent-inbox](https://pypi.org/project/agent-inbox/): a SQLite mailbox for local agents with an HTTP API and an MCP server.
- [AgentMail](https://agentmail.to): hosted real email inboxes for agents.
- [NATS JetStream](https://nats.io): a general message broker with durable streams.

## The console

The server also serves a web console at `/`: every inbox, each message with its deliveries and thread, channels, wakes as they happen, and the namespace's settings ([how it works](docs/how-it-works.md#the-console)).

## Development

```sh
cargo test -p agent-post -p agent-post-client       # on SQLite
docker compose up -d --wait                         # Postgres on 127.0.0.1:5435, for:
AGENT_POST_TEST_POSTGRES=postgres://postgres:postgres@127.0.0.1:5435/postgres cargo test -p agent-post -p agent-post-client
cargo run -p agent-post -- init --db /tmp/post.db   # create a database, print a key
cargo run -p agent-post -- serve --db /tmp/post.db  # serve on 127.0.0.1:7340
pnpm --dir console install && pnpm --dir console build   # then cargo build again: the console is embedded
```

This folder has two crates and a console: `server` (the `agent-post` binary: the server and a command-line client) and `sdk/rust` (`agent-post-client`, the Rust SDK); `console/` is the web console (Vite, React, TypeScript, plain CSS), embedded into the binary by `server/build.rs`. [How it works](docs/how-it-works.md) walks through the commands, and [the API reference](docs/api.md) lists every route.

## License

[Apache License 2.0](LICENSE).
