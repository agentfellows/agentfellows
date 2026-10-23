# RFC 0001: The server, its model and its API

- **Status:** Proposed
- **Date:** 2026-10-24

## Summary

`fella-server` runs an agent system for an application: its agents, their runs and budgets, the actions that wait for a person, the tools agents call, and the record of all of it, behind one HTTP API at `/v1` with an OpenAPI description, keys with scopes, and people who approve with passkeys. This RFC is its model: the things the server knows and the rules between them, designed for any application, not taken from one. The parts already in this crate (the audit chain, the ledger, tool call history, the outside services' clients, the secret stores, provider profiles and compute tiers) are used as they are.

It also places four things applications kept writing for themselves: an organisation of agents and people, work kept as templates and linked to the tracker the team already uses, stuck work raised to someone, and the machine an install runs on.

## What an application should not have to write

Take a small marketing desk: a researcher who finds things worth sharing, a writer who drafts posts, a lead who checks them, and a person who approves what goes out.

- **The agents and who they answer to:** the researcher and the writer are in a group led by the lead; the person owns the project.
- **Their limits:** the writer may spend $1 a day and run 15 minutes at a time, and may use only the tools it was given.
- **Their runs:** each task started in a sandbox, after every reason not to start was checked, followed to its end, its cost recorded exactly.
- **What waits for a person:** a post to publish, a payment, an email. A stolen key must not be able to approve it.
- **The tools:** web search, a post, the application's own actions, each call checked against rules and recorded.
- **The work:** goals, stories, review, a budget for a goal, kept in the team's own GitHub or Linear.
- **What is stuck:** a story sent back three times, runs failing twice, told to the lead and then to the person.
- **The machine:** backups that are checked, a database, updates with a way back.

Every application that runs agents for people needs all of these. Today each writes them again.

## The model

```mermaid
flowchart TB
  P["Project"] --> G["Groups<br/>(teams, departments)"]
  P --> M["Members<br/>(people and agents, each with a role)"]
  P --> PR["Provider profiles, tiers"]
  P --> C["Tool catalog<br/>(connector actions, webhook tools)"]
  P --> PO["Policies<br/>(guardrails, approval rules, holds)"]
  G --> M
  M --> A["Agent settings<br/>(instructions, model, limits, tools)"]
  A --> R["Runs"]
  R --> L["Ledger"]
  R --> TC["Tool calls"]
  R --> AP["Proposals<br/>(wait for a person)"]
  P --> AU["Audit chain"]
```

### Projects

A project holds everything else, and nothing crosses between projects. A local install has one; a hosted server has many, kept apart by row-level security. The audit chain is the project's: its hashes name the owner of a chain `company_id`, and that field stays the project's id.

### The organisation: groups, members, roles

- **A group** is a set of members with a name and, optionally, a lead and a parent group. A team, a department, a desk.
- **A member** is a person or an agent in the project, with a **role** the application names (`lead`, `writer`, `reviewer`) and a **grade** from an ordered list the application gives (`specialist` below `lead` below `director`).
- **Rules over the whole tree** are checked inside every change: no cycles, a lead is a member of its group, a member has one group. Reporting lines are data: who answers to whom.
- **Grades cap things the application chooses:** the highest compute tier a member's runs may use, the tools it may be given, the budget it may hold. The caps are a table the application sets, not code.

An application with no organisation uses one group and no grades.

### Agents

An agent is a member whose work is runs. Its settings are one versioned record; each change is a new revision, a run records the revision it used, and any revision can be restored.

| Setting | Example | Checked |
|---|---|---|
| Instructions | "You draft posts from the sources you are given." | 1 to 20,000 characters |
| Model | a provider profile and a model id, or a tier | the profile is the project's |
| Harness | `pi`, `opencode`, `claude-code` | one agent-workspace runs |
| Limits | $1 a day, 15 minutes a run, 20 runs a day | within the project's bounds |
| Tools | `web.search`, `posts.draft` | each is in the project's tool catalog |
| Hosts | `github.com` | host names only |

The tool list is checked against the project's catalog, never against a list written into the server: an application brings its own tools, and the server knows only their names, schemas and which need approval.

### The tool catalog

- **Connector actions:** a connector's actions, from its manifest, done by `fella-broker` with a key the agent never sees (the connectors RFC, next).
- **Webhook tools:** the application's own actions. The server calls the application's endpoint, signed, with the run's identity, and gives the answer to the agent. A story tool or a report tool is one of these.
- **Library tools:** memory (`memory_remember`, `memory_recall`, `memory_forget`) and mail, given by name.

Each entry carries its JSON Schema, whether it reaches outside (never given by default), whether its actions need approval, and its rate limits.

### Holds

A hold is a reason a run may not start, and every one is data with a sentence a person can read: a budget spent, a group paused, the project draining for an update, a member's runs for the day reached, a cap, a guardrail. Pre-flight checks every hold in a fixed order before anything starts and answers the first that holds. The same holds gate work that starts by itself (agent-shift's gate), and the same check answers "why is this not running?".

Budgets are holds on scopes the application chooses: a member, a group, the project, or a label the application gives work (a goal's budget is a label's), each per day, week or month in UTC.

### Runs

A run is one task given to one agent, in one agent-workspace session:

1. **Pre-flight:** the holds.
2. **Manifest:** the sandbox, model, tools, memory pack and network the run gets.
3. **Grants:** for the tools that need a key, made at the start, revoked at the end and by the kill switch.
4. **Session:** started in agent-workspace through the provider profile's client.
5. **Following:** the run's events, its tool calls through the gateway, its ledger entries copied once each.
6. **End:** an outcome (`done`, `error`, `stopped`, `refused`, `breaker`) in the same transaction as its last ledger entry, its memory episode and its audit event.

The kill switch stops every run of a project; stopping one run leaves its agent active.

### Proposals: what waits for a person

An action that needs a person is a proposal: what is proposed, by which run, whether that run read anything untrusted, who may decide, and when it expires. Kinds of proposal are data the application registers (`post.publish`, `member.hire`), each with who decides, how long it waits and what happens on approval: a connector action with a grant of its own, or a webhook to the application.

Deciding takes a person's passkey assertion, relayed by the application from its own page or given on a small approval page the server serves. An API key alone cannot approve anything.

### Escalation: what is stuck

Stuck work is one row per stuck thing, raised in the transaction that noticed it: a proposal waiting past a limit, runs of one agent ending in error twice in a row, a breaker, a hold that stopped a standing schedule, or a condition the application reports (a story sent back three times). It goes to the group's lead first, through a wake, and to the project's people after a time the application sets, as a notice through agent-herald. It ends when the work moves, a person marks it, or the lead answers. The limits are project settings.

### Work templates

Work is optional and separate: an application may keep its own, or use the server's.

- **The tree:** goals, then epics, then stories, each with an owner (a member), a state (`open`, `in progress`, `in review`, `done`), and an optional budget per month, kept as a label on the runs it starts.
- **Templates** (the name to settle: templates, playbooks or blueprints) are data: a tree of work with its roles, its review step, its schedule for standing work, and its tools. Installing one creates the groups, the agents' settings and the work it describes, which a person then adjusts.
- **Trackers:** the tree is kept in the team's own tracker, GitHub issues or Linear, behind one trait with an adapter for each. The tracker holds what people write; the server holds what it decides (who runs, what it cost, the review), and writes back a status comment.

### The machine

The parts of an install that are about one machine belong to `fella`, for any application: the built-in Postgres, backups restored into a throwaway database and their audit chain verified before they are kept, moving the database to another place, keeping the machine awake in working hours, and the drain and resume of an update (its RFC 0002).

## The API

`/v1`, HTTP and JSON, described by OpenAPI 3.1, the SDKs generated from it.

| Resource | Examples |
|---|---|
| `projects` | the one project, its settings, its holds |
| `groups`, `members` | the organisation, reporting lines, grades |
| `agents` | settings, revisions, restore |
| `profiles`, `tiers` | how agents reach models |
| `tools` | the catalog; webhook tools registered by the application |
| `runs` | start, stop, events (server-sent events), cost |
| `proposals` | list, decide (with a passkey assertion), expire |
| `escalations` | open ones, mark seen |
| `work` | goals, epics, stories, templates, tracker links |
| `audit` | list, search, verify |
| `keys`, `people` | API keys with scopes; people with passkeys |

- **Keys** belong to the application, carry scopes (`runs:start`, `agents:write`, `proposals:read`), are shown once and stored hashed, and every use is audited as that key.
- **Idempotency keys** on every create; cursor paging; errors with a code and a sentence; times in RFC 3339, UTC.
- **Webhooks** from an outbox written in the transaction that made the event, signed and retried.
- **Compatibility:** `/v1` only gains; removing takes `/v2`, both served for a time.

## Data

The server's tables are new, in a schema of their own (`agent_runtime`), installed with `migrate_in` in the caller's transaction and following the repository's ADR 0001: migrations only add, and the schema says which releases may read it. An application already holding its runtime tables keeps them until it moves; moving copies its data across, checks every audit chain, and keeps the original until the person confirms.

## Steps

Each step ends with the server running and its exit criterion met.

1. **The server.** `fella-server` with `/v1`, its OpenAPI description, projects, API keys with scopes, people with passkeys, and the audit chain. Exit: the description checks clean, and every endpoint has a test against a running server.
2. **The organisation and agents.** Groups, members, roles, grades and their caps; agents' versioned settings checked against the tool catalog. Exit: a project with two groups, a lead and three agents is made through the API alone, and every rule over the tree refuses what breaks it.
3. **Runs.** Holds, pre-flight, the manifest, grants, sessions, following, the ledger and the kill switch. Exit: a run started through the API ends in each outcome, its cost exact, and a hold of each kind refuses with its sentence.
4. **The tool gateway and proposals.** The catalog's three kinds of tool, guardrails on every call, proposals decided with a passkey. Exit: a webhook tool and a connector action are called by an agent; a proposal cannot be decided with an API key.
5. **Escalation.** Exit: each kind of stuck work reaches the lead and then a person, and ends when the work moves.
6. **Work templates and trackers.** Exit: a template installed from a file makes its groups, agents and work, kept in a GitHub repository, and the same in Linear.

## Questions

1. **The templates' name:** templates, playbooks or blueprints.
2. **Grades:** one ordered list per project, or none unless the application gives one (proposed: none unless given).
3. **Escalation in the server or in the application:** proposed in the server, since every application with leads needs it; an application without groups gets only the person.
4. **The first application on the server:** proposed as a small sample (one agent, a daily budget, web search, one webhook tool, a proposal, its audit log), before any larger application moves onto it.

## Not in this RFC

- Connectors as manifests, and the broker's actions behind them: their own RFC.
- Apple's on-device model as a provider: a small helper on the Mac that serves it as agent-workspace's upstream, in agent-workspace's own RFC.
- A feedback button for any application, sent to an endpoint its maker runs: its own RFC.
- Hosted projects, Linux packages, the Python SDK.
