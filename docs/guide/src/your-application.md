# Your application

AgentFellows runs agents for an application you build. The server keeps the runtime and its records, and the [console](console.md) is where your team operates it. Your application holds everything about your domain: its objects, its workflow, its tools and the pages its own users work in.

## What the server and the console do

The server and the console work the same way in every system, and they need no knowledge of your domain:

| Area | What it covers |
|---|---|
| Running | Runs and what each did, wakes, schedules, timers and waits, escalations, the server's health |
| What it is made of | Agents and their settings, tools, connections, model providers, budgets, memory, files |
| Who may act | People and their roles, API keys, passkeys, the audit log |
| Stopping | Stop every agent, pause one, stop a run |

To the server, a run is an agent given a task, along with its tool calls, its cost and its outcome. What the task means belongs to your application.

## What your application holds

| Part | Examples |
|---|---|
| Its objects | A news desk's stories, drafts and editions; a support desk's tickets, customers and replies |
| Its workflow | A story moves from pitched to drafted to checked to published. At each stage the application wakes an agent with a task, through `POST /v1/runs`, a signal or a schedule |
| Its pages | An editor reviews a draft beside its sources; a support lead reads a proposed reply beside the customer's history. These people may never need to open the console |
| Its tools | Its own APIs, given to agents as [webhook tools](tools.md), such as looking up an order or saving a draft |
| Its rules | Which calls need a person, such as publishing or a refund over a limit, set as each tool's [approval](approvals.md), and its own kinds of stuck work, raised as [escalations](notifications.md) |
| Its judgement | Whether a story was good or a customer was helped. The server records that a run ended `done`, and your application decides what that was worth |

## How the two connect

- **Labels.** A run carries labels such as `story:9`. The application finds its runs by label, and runs with the same `thread:` label share a conversation.
- **Links.** An escalation or a notification that the application raises carries a link into the application, such as `/stories/9`. The console shows the link beside the escalation.
- **Webhook tools.** An agent's call to one of the application's tools arrives signed, together with the run and, for an approved call, who approved it.
- **Events.** The [audit trail](audit-log.md) is delivered to the application's endpoint, in order, so the application can follow what happened without having to ask.
- **The API.** Everything the console shows, the application can read through `/v1` with its key, within the key's scopes. The [SDKs](sdk.md) are its TypeScript and Python clients.

The `news-desk` example in the repository is one such application: a Node process and one page built on the SDK, with its project operated from the console.
