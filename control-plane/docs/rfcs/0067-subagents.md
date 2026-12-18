# RFC 0067: Subagents

**Status:** Accepted, 2026-12-16; built, all four steps, and measured, 2026-12-16. Builds on [RFC 0041](0041-child-runs.md) (child runs), [RFC 0043](0043-a-runs-own-tools-and-skills.md) (a run's own tools and skills), [RFC 0045](0045-a-child-starts-its-own-conversation.md) (a child starts its own conversation), [RFC 0035](0035-every-run-admitted.md) (every run admitted) and [RFC 0026](0026-the-harnesses-agents-run-in.md) (the harnesses agents run in). Needs a change in agent-workspace, in an RFC of its own there.

## Summary

An agent hands a piece of its task to a subagent with the server's tool `subagent_run`. The server starts the piece as a child run of the same agent, in a sandbox of its own, and the tool call returns the child's answer. Every subagent is a run: admitted under the agent's, the project's and the machine's limits, charged to the budgets, recorded with its own tool calls, and listed on its parent's page. An agent's setting `subagents` chooses this (`server`), its harness's own subagent tool (`harness`, the default where the harness has one), or none (`off`, the default on any other).

## Terms

- **Harness:** the agent program in the sandbox: Claude Code, OpenCode, pi, Kodelet or goose.
- **Subagent:** a piece of an agent's task done with a context of its own, whose answer comes back to the agent that asked for it.
- **Parent and child:** the run that calls `subagent_run`, and the run it starts (RFC 0041).
- **Level:** an agent's `builtins`: `none`, `files`, `guarded` or `shell` (RFC 0026, RFC 0066).
- **Place:** a slot under a concurrency limit. agent-shift starts a run only when each limit it falls under has a free place: its agent's (`agent:<id>`), its project's, its profile's and the machine's (RFC 0036).

## What exists today

**Harness subagents.** Three harnesses have a subagent tool, each on at some levels only:

| Harness | Tool | On at |
|---|---|---|
| Claude Code | `Agent` (formerly `Task`), and `Workflow`, which runs several | `guarded`, `shell` |
| OpenCode | `task` | `files`, `guarded`, `shell` |
| goose | `summon` | `shell` |
| Kodelet | not allowed | |
| pi | none | |

A harness subagent runs inside the parent's sandbox and process. Its model requests and tool calls are recorded as the parent run's, with no mark of which subagent made them. It has all of the parent's tools.

**Child runs.** An application asks for a child with `POST /v1/runs` and `parent_run_id`. A child has its own record, tools and skills (RFC 0043), a fresh context (RFC 0045), its parent's labels, and a cost added to its parent's `tree_cost_usd`. Stopping a parent stops its children. When a child ends, its parent's agent is woken with the child's answer (`runs::wake_parent`). An agent cannot ask for a child itself.

## Problem

- An agent on pi, or on goose below `shell`, cannot split a task.
- Where a harness subagent exists, a person reading a run cannot tell what each subagent was asked, did or answered.
- A harness subagent cannot be given fewer tools than its parent.
- Whether an agent can split its work depends on its harness and level, not on a setting.

## Design

### 1. The setting `subagents`

A new field of an agent's settings:

| Value | The agent has | Its subagents |
|---|---|---|
| `server` | `subagent_run`; its harness's subagent tool off | Child runs, as sections 2 to 6 describe |
| `harness` (default on Claude Code, OpenCode and goose) | Its harness's subagent tool, at every level | Inside the run, as the harness runs them |
| `off` (default on any other harness) | Neither | None |

`harness` is refused for pi, which has no subagent tool, and for a harness agent-workspace cannot keep to the agent's level (section 7). A harness subagent has the parent's built-in tools at the agent's level and no more; at `guarded` its commands are checked as the parent's are. It takes no place of its own and is bounded by the parent run's budget and time. The rest of this RFC is about `server`.

A second field, `max_subagents`, from 1 to 10, default 3, bounds how many of one run's subagents are going at once.

### 2. The tool `subagent_run`

A library tool, done by the gateway. A run whose agent has `subagents: server` is given it, unless the run is itself a subagent or was asked for with its own `tools` (RFC 0043), which are then all it has. It is not in the tool catalog and not named in `tools`, as the brief tools are given (`briefs::tools_for`).

The model decides whether to split its task, so the tool's description says when it is worth it, as Claude Code's subagent tool's does: for separate pieces that each take real work and do not need each other's results, or a piece whose material would fill the run's context; not for a step of one or two tool calls, or for pieces that depend on each other, since a subagent starts with nothing of the run's context. It also says that a task must stand alone, and that an answer that comes later comes as a new task, so the run goes on or finishes rather than wait.

Arguments:

| Argument | Type | |
|---|---|---|
| `task` | string, 1 to 20,000 characters | What the subagent is to do |
| `tools` | array of strings, optional | Tools it may call, each one the parent run has, by its name or the name its harness shows the model: goose's `project__web_fetch_47131dd2` and OpenCode's `project_web_fetch` are `web.fetch`. Absent: the parent's, less `subagent_run` |
| `skills` | array of strings, optional | Skills it is given, each one the parent run has. Absent: the parent's |

The gateway asks for the child as `POST /v1/runs` would (`runs::request`): the same agent, the parent's labels (RFC 0041), the given tools and skills as the run's own (RFC 0043), the agent's model, level and time limit. The child is queued in agent-shift as any run is (`wakes::queue`).

Refused at once, with the reason as the tool's error, so the model can act on it:

| Case | Reason given |
|---|---|
| The run is a subagent | a subagent cannot start subagents |
| `max_subagents` of the run's subagents are going | the run already has N subagents going; wait for one to end |
| A tool or skill the parent does not have | the run may not give the tool X |
| What `POST /v1/runs` refuses: budget spent, `runs_per_day` reached, a hold | that refusal's own reason |

### 3. The wait

The call is held while the child runs, polling it each second as a held command is (`gateway::hold_command`), for at most 4½ minutes or the parent's time left, whichever is shorter (`gateway::time_left`). The harnesses give one tool call 5 minutes at most (section 7), so the call always answers before its harness gives up on it. It ends in one of four ways:

| What happens | The call returns | The parent is woken later |
|---|---|---|
| The child ends within the wait | `{run_id, outcome, reason, answer}`, the answer cut to 16 KB | No |
| The child waits for a place: a limit it falls under is full | At once: `{run_id, status: "queued", waiting_for}` and that its answer comes as a wake | Yes, when it ends |
| The wait ends with the child still going | `{run_id, status: "running"}` and that its answer comes as a wake | Yes, when it ends |
| The parent ends or is stopped | Nothing: the harness is gone | RFC 0041's rules: a stopped parent stops its children |

A wake is RFC 0041's: the parent's agent is woken on the parent's lane with the child's outcome and answer.

The child's row carries `awaited`, true while a call is holding for it. `runs::wake_parent` wakes no one for a child that is `awaited`. When a wait ends without the answer, the gateway clears `awaited` in one statement that also checks the child has not ended (`UPDATE … WHERE status <> 'ended'`). If the child ended in between, the call returns the answer instead. The row lock orders the two, so the answer is given exactly once: in the call or in a wake.

A harness may make several calls at once. Each child is a run of its own, in a sandbox of its own, placed on a sandbox host like any run (`sandbox_hosts::place`), and the calls wait side by side.

### 4. Limits

- **Concurrency.** A child takes a place under every limit a run of its agent falls under: `agent:<id>`, its project, its profile and the machine. Every sandbox going is counted. A parent waiting on a child holds its own place, so with an agent limited to one run at once a child cannot start until the parent ends; the call then returns at once, and the child's answer wakes the parent. No wait is ever held for a child that cannot start.
- **Budget.** A child is a run of its agent: it has its own run budget, and counts toward the agent's `daily_budget_usd` and `runs_per_day`, the project's and the labels' budgets. Its cost is added to its parent's `tree_cost_usd`.
- **Time.** A child has its agent's `run_minutes`. It may outlive its parent (RFC 0046).
- **Depth.** One level: a subagent is never given `subagent_run`.
- **At once.** At most `max_subagents` of a run's subagents are going (queued or running).
- **Stop.** Stopping a run stops its subagents (RFC 0041).

### 5. What a subagent starts with

As any child (RFC 0045): the agent's instructions, its notes and memory, the task, and no conversation. Nothing of the parent's context is passed. Files do not pass between sandboxes; a subagent returns its answer, or saves a file to the project's files with `knowledge_save` for its parent to read.

### 6. Records

- **Schema.** `agent_runtime.runs` gains `subagent boolean NOT NULL DEFAULT false` and `awaited boolean NOT NULL DEFAULT false`.
- **API.** A run has `subagent`. The list of runs takes `parent_run_id` already. An agent's settings have `subagents` and `max_subagents`.
- **Audit.** `tool.called` for `subagent_run`, with its sizes, as for any call. The child's `run.requested` names its parent and has `subagent: true`.
- **Console.** A run's page lists its subagents, each with its task, outcome, cost and a link. A child's page links its parent already.

### 7. agent-workspace

In an RFC of agent-workspace's own:

- **The harness tools by setting.** agent-workspace is told the agent's `subagents`. With `server` or `off` it turns Claude Code's `Agent` and `Workflow`, OpenCode's `task` and goose's `summon` off at every level. With `harness` it turns them on at every level, kept to the level's built-in tools.
- **Tool calls outlast the wait.** Measured on 2026-12-16 (agent-workspace RFC 0031): goose (21 minutes) and pi and Kodelet through `aw-tool` (5 minutes) wait for a late answer. Claude Code and OpenCode end a call at 60 seconds unless told; agent-workspace tells both 5 minutes, and OpenCode 1.18.34 ends one at 5 minutes whatever it is told. The server's wait stays below that.

## Not in this RFC

- **A subagent of another agent.** Briefs (RFC 0025) or an application's child run.
- **Subagents with instructions or a model of their own.** `tools` and `skills` narrow a child; a different role is a different agent.
- **A sandbox shared** by parent and child.

## What does not change

- An application asks for child runs with `parent_run_id`, and is woken by them, as before.
- An agent with `subagents: harness` runs as agents run today, its harness's subagent tool on at every level.

## Steps

1. **The server's subagents.** The settings `subagents` and `max_subagents`; `subagent_run` given and done by the gateway; the columns `subagent` and `awaited`; the wait, the refusals, the wake skipped for an awaited child. Exit: an integration test in which a run calls `subagent_run` through the MCP door and gets its child's answer; one in which the child waits for a full limit and the call returns at once, then the parent is woken; one for each refusal.
2. **agent-workspace** (its RFC): the harness tools by setting, the timeouts. Exit: its image tests list the harness's subagent tool with `harness` and not otherwise, at each level; a call held 6 minutes returns on pi.
3. **The console, the SDKs and the guide:** subagents on a run's page, the two settings, the run's `subagent`, a guide page Subagents under Execute, the changelog. Exit: a person finds each subagent of a run from its page.
4. **Measured.** Five tasks that split into pieces, such as reading three pages and writing one summary, with `subagents` set to `server`, `harness` and `off` on goose and OpenCode, on a hosted model and a local one; compared on done, cost and time, written here. pi was dropped for OpenCode: it failed too many tasks on the local model to compare.

## Exit criteria

- An agent on any harness, at any level, can hand a piece of its task to a subagent and receive its answer.
- Each `server` subagent is a run with its own page, tool calls and cost, under its parent, admitted under every limit its agent falls under.
- A subagent has only the tools its parent gave it.
- No call waits on a child that cannot start.
- An agent set to `harness` uses its harness's own subagents, kept to its level.

## Decided

On 2026-12-16:

1. **The same agent only.** Another agent's work goes through briefs or an application.
2. **`subagents` chooses** `server` (default), `harness` or `off`. The changelog names what `server` changes for an OpenCode agent at `files` or above and a Claude Code agent at `guarded` or `shell`, whose own subagent tool it turns off.
3. **The call waits** 4½ minutes or the parent's time left, whichever is shorter, then the answer comes as a wake. First answered 10 minutes; OpenCode ends any tool call at 5 minutes, so the wait stays below that for every harness.
4. **A child queues as any run.** It takes a place under every limit, and a call never waits on a child that a full limit holds back. This replaces the first answer, children on their parent's place, which agent-shift cannot do: every run falls under its agent's own limit.
5. **One level deep.** `max_subagents`, 3 by default, bounds a run's subagents at once.
6. **Changed after step 4: the harness's own subagents are the default** where the harness has them, `off` on any other. The server's take a little longer and cost up to twice as much, so they are a choice, for an agent whose pieces should each run in a sandbox of their own, with their own page, tools, cost and limits.

## Step 4: measured

Five tasks, each with three independent pieces and one combined result, checked from the tool calls the run made: a briefing from three sources, three tickets triaged, three deliveries traced, a how-to from three pages, and hours added from three teams. Each was run told to split it ("Do each of the three pieces in a subagent of its own"), twice, and left to choose, once, for each harness and setting. The time runs from asking to the whole task done, its subagents included; the cost is all of it, read from the ledger. The scripts and every trial's result, the rounds set aside included, are in [`bench/subagents`](../../bench/subagents/README.md).

On Claude Opus 5.5, told to split, 10 trials a row:

| Harness | `subagents` | Done | Split | Subagents done | Median time | Median cost |
|---|---|---|---|---|---|---|
| goose | `server` | 10/10 | 10/10 | 30/30 | 19 s | $0.057 |
| goose | `harness` | 10/10 | 10/10 | | 17 s | $0.061 |
| goose | `off` | 10/10 | | | 10 s | $0.020 |
| OpenCode | `server` | 10/10 | 10/10 | 30/30 | 19 s | $0.085 |
| OpenCode | `harness` | 10/10 | 10/10 | | 17 s | $0.048 |
| OpenCode | `off` | 10/10 | | | 11 s | $0.020 |

Left to choose, all 30 were done, in 8 to 11 seconds for about $0.02, and none was split, in any setting. The 90 trials cost $3.87.

On qwen3.5:9b through Ollama, on one machine's GPU, told to split (45 of the 60 trials), goose's were done in 56 s with the server's subagents, 60 s with its own and 28 s alone; OpenCode's took 620 s, 179 s and 125 s. Each of OpenCode's server subagents made two or three model calls in four to eight minutes: four OpenCode processes shared one GPU. Three of its answers came as wakes. Left to choose, qwen3.5:9b split none of the 30.

What this shows:

- **Both kinds of subagent work.** On the hosted model every trial was done and every server subagent finished within the call's wait.
- **The server's take about 2 seconds more** than the harness's own, and cost the same on goose and 1.8 times as much on OpenCode, whose every subagent starts with the agent's full instructions and tools.
- **Not splitting is cheapest** for tasks this small: half the time and a third of the cost. Neither model split a task unasked.
- **What the server's add is not speed:** each subagent runs in a sandbox of its own, on any of the profile's sandbox hosts, and has its own page, tool calls, cost and limits. Hence decision 6.
