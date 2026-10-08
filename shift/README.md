# agent-shift

Durable shifts for AI agents.

**The event-to-run layer for ambient agents:** it turns events into agent runs, merges bursts, runs one shift per agent at a time, asks your gate first, and survives crashes and deploys.

Ambient agents act on events rather than on chat: a new ticket, a message from another agent, a failed build, a morning schedule, a human's approval. agent-shift turns those events into agent runs, called shifts, and keeps all of it through crashes, restarts and deploys.

```text
 events                      agent-shift                                   your executor
 ──────                      ───────────                                   ─────────────
 new ticket      ──┐
 agent message   ──┤         merge a burst into one wake per agent
 schedule tick   ──┼──wake──► ask your gate: run now, refuse, or later ──shift──► run the agent
 approval given  ──┤         one shift per agent, a cap on all of them           (any sandbox,
 build failed    ──┘         durable waits, cancel, a record of every shift       API or function)
```

It is a Go library. It runs inside your program, on your Postgres database, with no extra server.

## The problem

You have agents that should act when something happens. The first version is a loop or a webhook handler that calls the agent. Then five things go wrong:

1. **A burst becomes a bill.** Ten tickets arrive in a minute, and the agent runs ten times, each run reading the same queue. One run reading all ten would do.
2. **The same agent runs twice at once.** Two events arrive together, two runs start, and both edit the same files, reply to the same customer, or spend the same budget.
3. **Work is lost on restart.** The process restarts after the event was taken and before the run started. Nobody notices.
4. **Waiting is fragile.** An agent proposes an action and a human must approve it. The approval comes two days later, after three deploys, and the code that was waiting no longer exists.
5. **There is no single place to say no.** A budget is spent, an agent is paused, a provider is rate limiting. Every trigger has to check, and one of them forgets.

A job queue solves part of the third. A workflow engine solves the third and fourth, if you design the rest yourself. agent-shift is that design, written once, for agents.

## Use cases

| You are building | What agent-shift does for it |
|---|---|
| **A support agent** that answers tickets | Ten tickets in a minute wake the agent once. It reads all ten in one shift |
| **Coding agents**, one per repository, fixing failed builds and review comments | Never two shifts on one repository at once. A comment that arrives mid-shift wakes the agent again when the shift ends |
| **A team of agents** that message each other through a mailbox | The mailbox's wake signal becomes a shift. A busy conversation costs one shift per agent, not one per message |
| **Scheduled agents**: a daily report, a weekly digest | Cron schedules stored in the database. You choose whether ticks missed during downtime run late or are skipped |
| **Agents that need a human's approval** before they act | The agent asks and its shift ends. The approval, hours or days later, wakes the agent with the decision. The wait survives restarts and deploys |
| **A fleet with a budget** | Your gate is asked before every shift and can refuse or defer it. A cap on concurrent shifts protects your provider's rate limits |
| **Agents that follow up** | A shift can end with "wake me in two hours". The timer is stored, not held in memory |
| **Self-scheduling agents** that decide when to come back | Through a tool your application gives it, an agent sets its own timers and schedules: "every hour until the PR merges". Each one has an end, limits stop runaway loops, and your gate still decides every shift |

## What it does

| Feature | Meaning |
|---|---|
| **Wakes** | Any event becomes a wake for an agent: a function call, from a webhook, a mailbox, a schedule or your own code |
| **Merged bursts** | Wakes for one agent within a window become one shift, with every wake's reason attached |
| **One shift per agent** | At most one shift runs for an agent at any time. A cap limits shifts across all agents |
| **A gate** | Your function is asked before each shift: run, refuse with a reason, or try again at a given time |
| **An executor** | Your function runs the agent: in a sandbox, through an API, or in process. agent-shift does not care how |
| **Durable waits** | A shift can end waiting for a signal (an approval) or a time. The wait outlives restarts and deploys |
| **Schedules** | Cron schedules per agent, with a choice of backfill |
| **Self-scheduling** | An agent's own timers and schedules, set through your application, with an owner, an end, and limits per agent |
| **Control** | Pause an agent, resume it, cancel a shift in progress, all through the library |
| **Commit with your data** | Wake an agent in the same database transaction as your own change: both commit, or neither does |
| **A record** | Every shift, with the wakes it answered, the gate's decision, its times and its outcome, queryable |

## What it is not

> **agent-shift is not a general job queue or workflow engine.** It is built on one ([DBOS](https://github.com/dbos-inc/dbos-transact-golang)) and is shaped for agents: one shift per agent, merged bursts, a gate.

## How it is built

A Go library that runs inside your program. Its state lives in your Postgres database, in its own schema, so a wake can commit in the same transaction as your own change. Durability comes from [DBOS Transact](https://github.com/dbos-inc/dbos-transact-golang), an open-source library that checkpoints each step in Postgres. SQLite is planned for local, single-process use. A server mode with an HTTP API, for programs not written in Go, may follow.

See [docs/architecture.md](docs/architecture.md).

## Status

Early development. **Not ready for use: the API will change before v0.1.0.** agent-shift is moving to Rust, as a state machine on Postgres without a workflow engine ([ADR 0007](docs/decisions/0007-rust-as-implementation-language.md), [ADR 0009](docs/decisions/0009-a-state-machine-on-postgres.md)); the Go version on DBOS described below is the reference until the Rust one passes the same tests, and only the Rust one will be released. The core (M1) is built and tested: wakes, merged bursts, one shift per agent, the gate, the executor and the record, on Postgres, including recovery when the application is killed or rebuilt and when Postgres restarts in the middle of a shift. Waits, schedules and control are next. The design is in [docs/](docs/), and the work is planned in [docs/milestones/](docs/milestones/).

| Milestone | Delivers | Status |
|---|---|---|
| [M0: Face](docs/milestones/m0-face.md) | Repository, design records | ✅ |
| [M1: Core](docs/milestones/m1-core.md) | Wakes, merged bursts, one shift per agent, the gate, the executor, the record, on Postgres | ✅ |
| [M2: Waits and schedules](docs/milestones/m2-waits-and-schedules.md) | Durable waits for signals and times, cron schedules, self-scheduling | ⚪ |
| [M3: Control](docs/milestones/m3-control.md) | Pause, resume, cancel, queries over the records | ⚪ |
| [M4: Comparison and public release](docs/milestones/m4-comparison-and-release.md) | First real use, a hands-on comparison, examples, `v0.1.0` | ⚪ |
| [M5: SQLite and fairness](docs/milestones/m5-sqlite-and-fairness.md) | SQLite for one process, fairness between agents, `v0.2.0` | ⚪ |

## Related projects

Other projects work on nearby problems. This list describes them from their own pages and makes no claim about which is better.

- [DBOS Transact](https://github.com/dbos-inc/dbos-transact-golang): durable workflows as a library on Postgres. agent-shift is built on it.
- [Temporal](https://temporal.io): a durable workflow engine run as a separate service.
- [Inngest](https://www.inngest.com): event-driven durable functions with debounce and keyed concurrency limits.
- [Hatchet](https://hatchet.run): a task queue and workflow engine on Postgres with keyed concurrency strategies.
- [Google ADK ambient agents](https://adk.dev/runtime/ambient-agents/): a runtime for agents that run in the background on events, with trigger endpoints for Pub/Sub and Eventarc, a limit on concurrent invocations, and retries with backoff.
- [LangGraph Platform](https://www.langchain.com/langgraph-platform): hosting for LangGraph agents, with cron jobs and choices for handling a new input while a run is in progress.

## License

[Apache License 2.0](LICENSE).
