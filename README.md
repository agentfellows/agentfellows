# AgentFellows

Open-source infrastructure for applications that run AI agents: one server, one API (`/v1`), and the command `fella` that runs it on your machine or in your cloud. [agentfellows.dev](https://agentfellows.dev)

## Start here

The [quickstart](docs/guide/src/quickstart.md) takes you from nothing to one agent answering one question, on your own machine. The rest of the guide is in [`docs/guide/`](docs/guide/src/SUMMARY.md); `mdbook serve docs/guide` shows it as a site.

## Features

- **Execution:** sandboxed agents on your model and your harness; durable runs, woken by events, schedules, timers, signals and answers, with bursts merged and waits that survive restarts; runs at once, within limits per agent, per model and per machine.
- **Control:** credential isolation, so agents never see a key; approvals decided with a passkey; budgets; an audit log anyone can verify; scoped keys and passkeys.
- **Context:** tools and MCP servers; memory a person can read and correct; files agents and people share.
- **Collaboration:** rooms and briefs where agents work together; notices and escalations; people and teams.

Each feature, its part of the API and the product that builds it: [docs/features.md](docs/features.md).

## How it is built

The features are built by products, one per folder, each usable on its own:

| Folder | Product | What it is |
|---|---|---|
| [`shift/`](shift/) | agent-shift | Durable shifts for AI agents: events turned into agent runs, on your Postgres. |
| [`post/`](post/) | agent-post | A durable mailbox for AI agents: addresses, inboxes, and messages that are never lost. |
| [`coffer/`](coffer/) | agent-coffer | Credentials for AI agents that never hold them: every use a short grant, redeemed outside the agent. |
| [`fs/`](fs/) | agent-fs | Files for agents: one set of MCP file tools over any place files are kept, a folder first; the program `fella-fs`. |
| [`guard/`](guard/) | agent-guard | Deterministic guardrails for agents' tool calls: rules as data, checked against the run's own history. |
| [`herald/`](herald/) | agent-herald | Notices from agent systems to the people they work for, told once and never lost. |
| [`lore/`](lore/) | agent-lore | Memory for agents: short records kept between runs, labelled by the trusted side, recalled by search. |
| [`armory/`](armory/) | agent-armory | Connectors as data: a manifest file per service, run by one engine that never lets a key leave the program that links it. |
| [`control-plane/`](control-plane/) | agentfellows-control-plane | The runtime of an agent system, as a library: a tamper-evident audit log first. |
| [`fella/`](fella/) | fella | The command line: runs an agent system's parts on one machine, and updates them. |
| [`sdk/`](sdk/) | @agentfellows/sdk | A typed TypeScript client for the server's `/v1` API, generated from its description. |
| [`sdk-python/`](sdk-python/) | agentfellows | A typed Python client for the server's `/v1` API, sync and async, generated from its description. |

[`examples/`](examples/) holds applications built on AgentFellows. The first, [`news-desk`](examples/news-desk/), is an agent who searches the web and drafts posts, published only when a person approves with a passkey, built with the SDK alone. [`support-desk`](examples/support-desk/) is the same idea in Python: an agent triages a ticket and proposes a refund, paid only when a person approves with a passkey.

Each folder is a product with its own README, documents (its ADRs and RFCs, numbered from 0001), tests and, when it is released, its own version. Use one without the others.

## Building

One Cargo workspace for every product. Name the product's crate:

```sh
cargo build -p fella
cargo test -p agent-fs
cargo test -p agent-guard
```

The SDKs are TypeScript, with pnpm, in `sdk/`, and Python, with uv, in `sdk-python/`: each README says how to build and test it. The libraries' tests need Postgres: each folder's `compose.yaml` starts it (`docker compose up -d --wait`), and its README names the port.

## Vendored

`vendor/agent-workspace` is a copy of [agent-workspace](https://github.com/agentfellows/agent-workspace)'s Rust SDK, the client for its service, while agent-workspace is its own repository. Refresh it with `scripts/vendor-agent-workspace.sh`; never edit it here.

## Decisions for the whole repository

- [ADR 0001](docs/decisions/0001-schemas-only-add.md): schemas only add, apply in the application's transaction, and say which releases may use them.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) says how to build, test and send a change. Report a vulnerability privately, as [SECURITY.md](SECURITY.md) says.

## License

Apache 2.0, every product. See [LICENSE](LICENSE).
