# RFC 0001: The server, its model and its API

- **Status:** Accepted on 2026-10-24; steps 1 to 5 built, step 6 (templates and trackers) not yet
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
  P --> M["Members<br/>(people and agents, each with a role and a grade)"]
  P --> GR["Grades and roles<br/>(records the application defines)"]
  P --> EP["Escalation policies"]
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

### The organisation: a framework, not a fixed shape

The organisation is built from data the application or its person defines, and from a few interfaces where code is needed. Nothing in the server names a level, a role or a department.

- **A group** is a set of members with a name and, optionally, a lead and a parent group: a team, a department, a desk.
- **A member** is a person or an agent in the project, with a **role** and a **grade**, both the application's, and the member it answers to. Reporting lines are data.
- **Rules over the whole tree** are checked inside every change: no cycles, a lead is a member of its group, a member has one group.

**Grades are records the application defines**, with its own names; the server reads their fields and never their names. A project without grades has none, and nothing is capped by grade.

| Field | Example: a lead specialist |
|---|---|
| `slug` | `lead_specialist` |
| `name`, `description` | Lead Specialist; leads a piece of work in a team |
| `level` | 3: an order, higher is more senior |
| `max_tier` | T2 |
| `models` | the model kinds and names allowed, such as local models and one provider |
| `default_model` | what a new agent of this grade starts with |
| `daily_budget_max` | the most a member of this grade may hold a day |
| `tools` | the tools this grade may be given |
| `may_decide` | the kinds of proposal this grade may decide, if any |

Every check that uses a grade (a tier, a model, a budget, a tool, a decision) reads this record. **Roles** are records too (`slug`, `name`, `description`, and the tools and settings an agent in the role starts with), used by templates and by hiring.

### Agents

An agent is a member whose work is runs. Its settings are one versioned record; each change is a new revision, a run records the revision it used, and any revision can be restored.

| Setting | Example | Checked |
|---|---|---|
| Instructions | "You draft posts from the sources you are given." | 1 to 20,000 characters |
| Model | a provider profile and a model id, or a tier | the profile is the project's |
| Harness | `pi`, `opencode`, `claude-code`, `kodelet` | one agent-workspace runs |
| Limits | $1 a day, 15 minutes a run, 20 runs a day | within the project's bounds |
| Tools | `web.search`, `posts.draft` | each is in the project's tool catalog |
| Hosts | `github.com` | host names only |

The tool list is checked against the project's catalog, never against a list written into the server: an application brings its own tools, and the server knows only their names, schemas and which need approval.

### The tool catalog

- **Connector actions:** a connector's actions, from its manifest, done by `fella-broker` with a key the agent never sees ([RFC 0002](0002-connectors-and-the-broker.md)).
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

### Escalation: what is stuck, by policies

Stuck work is one row per stuck thing, raised in the transaction that noticed it: a proposal waiting past a limit, runs of one agent ending in error twice in a row, a breaker, a hold that stopped a standing schedule, or a condition the application reports through the API (a story sent back three times). It ends when the work moves, a person marks it, or a target answers.

Who hears of it is an **escalation policy**, data in the manner of an on-call service's:

| Step | Tell | Move on if nobody acts within |
|---|---|---|
| 1 | the group's lead | 24 hours |
| 2 | the lead's manager, or any member of grade level 5 and above | 8 hours |
| 3 | the project's person, as urgent | |

- **Targets:** a member, a role, the group's lead, the lead's manager, a grade level and above, or a person.
- **Repeats:** a policy may start again from its first step a set number of times.
- **Rules** choose the policy: by kind of stuck work, by group, by urgency. A project has a default.
- **Delivery:** an agent target is woken through agent-shift; a person is told through agent-herald, with its quiet hours and digest.
- **Later:** rotas of people on call, for applications that need them.

A project without groups sends everything to its person.

### Templates and work

Work is optional and separate: an application may keep its own, or use the server's.

- **The tree:** goals, then epics, then stories, each with an owner (a member), a state (`open`, `in progress`, `in review`, `done`), and an optional budget per month, kept as a label on the runs it starts.
- **Templates** are data: a whole organisation and its work in one file: its grades, roles, groups, escalation policies, agents' starting settings, and a tree of work with its review step, its schedule for standing work and its tools. Installing one creates all of it, which a person then changes from the application. A marketing company is one template.
- **Trackers:** the tree is kept in the team's own tracker, GitHub issues or Linear, behind one trait with an adapter for each. The tracker holds what people write; the server holds what it decides (who runs, what it cost, the review), and writes back a status comment.

### Where an application plugs in

Most customising is data: grades, roles, groups, policies, holds' limits, templates. Where an application needs behaviour of its own, it implements one of a few interfaces: a trait when it embeds this crate, an interface in the SDK, or a webhook when it uses the API.

| Interface | What it adds | Example |
|---|---|---|
| `Hold` | a reason a run may not start | not on the team's holidays |
| `EscalationTarget` | a way to find who to tell | whoever owns the client's account |
| `Tracker` | where work is kept | GitHub, Linear |
| `Check` | a rule on an agent's settings | a writer must have `posts.draft` |
| `Channel` | where a notice goes | agent-herald's channels |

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

## How the server is built

Reviewed with the maintainer on 2026-10-24, after the first two pieces were built. Kept from the start:

- **Changes compose.** Every change is a function over the caller's transaction, as `audit::append` is, so a run's many steps, or a project and its first key, happen together or not at all.
- **Tables named in full**, `agent_runtime.<table>`, except the audit chain's, which applications share; the server refuses to start unless that name resolves to its own table.
- **Every request has an id**, the client's `X-Request-Id` when sensible or a new one, on its answer and in one JSON log line per request.

Planned, each before the step that needs it:

| What | Why | Before |
|---|---|---|
| Idempotency keys on every create | a retried request must not start a run twice | step 3, runs: built 2026-10-24, on every create but those answering a secret shown once |
| Counters (requests, errors, runs, spend) | to see the server's health without reading logs | step 3: requests, refusals, failures and replays at `/v1/metrics` built 2026-10-24; runs and spend with runs |
| Row-level security per project | a query that forgets its project filter must still see only its own | hosting many projects |
| Rate limits per key | a runaway client must not flood the server | hosting |
| A short cache of verified keys, cleared on revoke | each request looks its key up today | when traffic needs it |
| Time-ordered ids (UUIDv7) | random ids spread new rows across the index | when every database is Postgres 18 |

Accepted: the audit chain takes one event at a time per project, which is what makes it tamper-evident and limits a project to hundreds of changes a second.

## Steps

Each step ends with the server running and its exit criterion met.

1. **The server.** `fella-server` with `/v1`, its OpenAPI description, projects, API keys with scopes, people with passkeys, and the audit chain. Exit: the description checks clean, and every endpoint has a test against a running server. Built on 2026-10-24.
2. **The organisation and agents.** Groups, members, roles, grades as records and the checks that read them; agents' versioned settings checked against the tool catalog. Exit: a project with two groups, a lead, three agents and its own grades is made through the API alone, and every rule over the tree and every grade's limit refuses what breaks it. Built on 2026-10-24.
3. **Runs.** Holds, pre-flight, the manifest, grants, sessions, following, the ledger and the kill switch. Exit: a run started through the API ends in each outcome, its cost exact, and a hold of each kind refuses with its sentence. Built on 2026-10-24; tool grants come with the tool gateway in step 4. Agents' memory through agent-lore, the pack at a session's start, the episode at a run's end and the library tools, built on 2026-10-25.
4. **The tool gateway and proposals.** The catalog's three kinds of tool, guardrails on every call, proposals decided with a passkey. Exit: a webhook tool and a connector action are called by an agent; a proposal cannot be decided with an API key. Built on 2026-10-24: the gateway, webhook tools, guardrails and proposals, then connector actions through `fella-broker` ([RFC 0002](0002-connectors-and-the-broker.md)).
5. **Escalation policies.** Exit: each kind of stuck work follows its policy's steps, targets and repeats to a person, and ends when the work moves. Designed in [RFC 0004](0004-escalation-policies.md); built on 2026-10-24, with agent-shift's wakes and agent-herald's notices inside the server.
6. **Templates and trackers.** Exit: a template installed from a file makes its grades, roles, groups, policies, agents and work, kept in a GitHub repository, and the same in Linear.

The first application on the server is a small demo app: one agent, a daily budget, web search, one webhook tool, a proposal and its audit log, built with the SDK from a fresh clone. It runs before any larger application moves onto the server. Its design, with the SDK's, is [RFC 0003](0003-the-typescript-sdk-and-the-demo-app.md); built on 2026-10-24 as `examples/news-desk/`.

## Answers

Answered by the maintainer on 2026-10-24:

1. **The name is "templates"**, kept simple.
2. **Grades are records the application defines**, with their own names and limits; a project has none unless given.
3. **Escalation is in the server**, as policies with steps, targets, waits and repeats; rotas of people on call come later.
4. **A demo app comes first**, before a larger application moves onto the server.

## Not in this RFC

- Connectors as manifests, and the broker's actions behind them: their own RFC, [0002](0002-connectors-and-the-broker.md).
- Apple's on-device model as a provider: a small helper on the Mac that serves it as agent-workspace's upstream, in agent-workspace's own RFC.
- A feedback button for any application, sent to an endpoint its maker runs: its own RFC.
- Hosted projects, Linux packages, the Python SDK.
