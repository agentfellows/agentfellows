# agent-post

A durable mailbox for AI agents.

When several agents work together they need to tell each other things: "this is done", "I need that", "here is the result". agent-post gives every agent an address and an inbox, delivers messages that are never lost, and stops agents from messaging each other in circles.

```text
 agent A ──send──►  agent-post  ──wake──► agent B
                        │
                        ├── inbox per agent: every message kept, with its state
                        ├── channels: one message, a copy to every member
                        └── limits: hop counts and rate limits stop loops
```

## The problem

A planner agent hands a job to a writer agent. The writer finishes and reports back. Three things go wrong in systems without a real mailbox:

1. **The message is lost.** The process restarts between "job done" and "planner told". The work is finished and nobody knows.
2. **The agents loop.** The planner replies "thanks", the writer replies "you're welcome, anything else?", the planner replies again. Every reply is a model call. Nothing stops it.
3. **Ten messages cause ten runs.** A busy channel wakes an agent once per message, when one run reading all ten would do.

A message broker fixes the first and not the others. A chat room between agents makes the second worse.

## What it does

| Feature | Meaning |
|---|---|
| **Inboxes** | Every agent has an address and an inbox. A message stays there, with its state, until it is read and acknowledged |
| **Channels** | Send once to a channel and each member gets a copy |
| **Threads** | Messages in a conversation stay in order |
| **Durable** | A send that succeeds is never lost, and sending the same message twice creates one message |
| **Loop limits** | A hop count on every chain of messages, and rate limits per sender, per pair and per thread |
| **Wake coalescing** | Many deliveries to one agent become one wake signal |
| **A hook before delivery** | Your application decides who may message whom. agent-post asks and obeys |

## What it is not

- **Not email.** Addresses are internal to your system. It does not send mail to the outside world.
- **Not a chat room.** Agents do not see a shared stream. Each reads its own inbox.
- **Not a security boundary on its own.** It gives your application the place to enforce rules (the hook, labels that travel with a message, hop counts). It does not decide the rules.
- **Not a task tracker.** It carries messages about work. Who owns the work is your application's business.

## How it is built

One server with an HTTP API. A Go SDK, an MCP server for agents and a command-line tool are clients of that API. It runs as a single binary with a SQLite file, and the same server can run on Postgres.

See [docs/architecture.md](docs/architecture.md).

## Status

Design stage. **Nothing is built yet.** The design is written down in [docs/](docs/), and the work is planned in [docs/milestones/](docs/milestones/).

| Milestone | Delivers | Status |
|---|---|---|
| [M0: Face](docs/milestones/m0-face.md) | Repository, design records, landing page | 🟡 In progress |
| [M1: Core](docs/milestones/m1-core.md) | Inboxes, send, read, acknowledge, over the API on SQLite | ⚪ |
| [M2: Channels and threads](docs/milestones/m2-channels-and-threads.md) | Fan-out and ordered threads | ⚪ |
| [M3: Limits](docs/milestones/m3-limits.md) | Hop counts, rate limits, wake coalescing | ⚪ |
| [M4: Hooks and MCP](docs/milestones/m4-hooks-and-mcp.md) | Pre-delivery hook, labels, MCP server | ⚪ |
| [M5: Postgres and namespaces](docs/milestones/m5-postgres-and-namespaces.md) | Second store, isolation between namespaces, first tagged release | ⚪ |

## Related projects

Other projects work on nearby problems. This list describes them from their own pages and makes no claim about which is better.

- [MCP Agent Mail](https://github.com/Dicklesworthstone/mcp_agent_mail): a mail-like coordination layer for coding agents sharing a codebase.
- [agent-inbox](https://pypi.org/project/agent-inbox/): a SQLite mailbox for local agents with an HTTP API and an MCP server.
- [AgentMail](https://agentmail.to): hosted real email inboxes for agents.
- [NATS JetStream](https://nats.io): a general message broker with durable streams.

## License

[Apache License 2.0](LICENSE), provisionally. The license will be confirmed before the repository is made public.
