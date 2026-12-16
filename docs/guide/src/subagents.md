# Subagents

An agent can hand a piece of its task to a subagent: another run of the same agent, in a sandbox of its own, that does the piece and returns its answer. A task that splits, such as reading three pages and writing one summary, is done in parallel, and each piece is a run you can follow, limit and pay for on its own.

The examples use the [SDK](sdk.md)'s client, `fella`, and an agent's id, `agentId`.

## Choose who runs them

The setting `subagents` chooses who runs an agent's subagents:

| `subagents` | A subagent is |
|---|---|
| `harness` | the harness's own subagent, inside the run: Claude Code's `Agent`, OpenCode's `task`, goose's `summon`. The default on those three harnesses |
| `server` | a run of the server's, started with the tool `subagent_run`, in a sandbox of its own |
| `off` | not started: the agent works alone. The default on any other harness |

Choose `server` to spread an agent's work over sandboxes. A harness's own subagents share the run's sandbox, its tools and its budget, and have no page of their own. The server's each run in a sandbox of their own, on any of the profile's [sandbox hosts](sandbox-hosts.md), with their own tool calls, cost and page, under every limit their agent falls under. On a hosted model each takes a few seconds longer to start than the harness's own, and may cost more: each begins with the agent's instructions and tools.

With `server` and `off`, the harness's own subagent tool is turned off at every level. `harness` is taken only on `claude-code`, `opencode` and `goose`, and gives the harness's subagent the tools the run's [`builtins`](agents.md#choose-what-its-harness-may-do) allow, and no more.

`max_subagents`, from 1 to 10, default 3, bounds how many of one run's subagents are going at once.

```ts
await orThrow(
  fella.PUT("/v1/agents/{id}/settings", {
    params: { path: { id: agentId } },
    body: {
      instructions: "Research a question and write a short report.",
      harness: "goose",
      subagents: "server",
      max_subagents: 3,
      daily_budget_usd: 5,
    },
  }),
);
```

```python
fella.revise_agent(
    agent_id,
    instructions="Research a question and write a short report.",
    harness="goose",
    subagents="server",
    max_subagents=3,
    daily_budget_usd=5,
)
```

The console sets both under **Subagents** on an agent's settings page.

| | `server` | `harness` |
|---|---|---|
| Sandbox | one for each subagent | the run's |
| Page, tool calls and cost | its own | the run's |
| Limits and budgets | each it falls under, as any run | the run's |
| Harnesses | all | `claude-code`, `opencode`, `goose` |

## The tool

A run of an agent with `subagents: server` is given the tool `subagent_run`:

| Argument | |
|---|---|
| `task` | What the subagent is to do, up to 20,000 characters |
| `tools` | Optional. Tools it may call, each one the run has. Absent: the run's |
| `skills` | Optional. Skills it is given, each one the run has. Absent: the run's |

A subagent starts as any run of its agent: its instructions, notes and memory, and the task. Nothing of the run's conversation is passed, so the task says all it needs. Files stay in each sandbox; a subagent returns its answer, or saves a file to the project's [files](files.md).

The call waits for the subagent's answer, up to 4½ minutes or the run's time left:

| What happens | The call returns |
|---|---|
| The subagent ends in time | its `outcome` and `answer` |
| It waits for a place, because a limit it falls under is full | at once, with its `run_id` and `waiting_for` |
| The wait ends with it still going | its `run_id` and `status` |

In the last two, the answer comes later: when the subagent ends, its agent is [woken](durable-runs.md#wake-an-agent) on the run's lane with the subagent's outcome and answer. That is a new run with the run's labels, which starts once the run has ended, since a lane runs one at a time. A harness may call the tool several times at once, and the subagents run side by side.

The call is refused, with the reason for the agent to read, when the run is itself a subagent, when `max_subagents` are going, when it names a tool or skill the run does not have, or when a new run would be refused: a budget spent, `runs_per_day` reached, a hold.

A run asked for with its own `tools` has only those, and no `subagent_run`.

## Hand pieces to other agents

A subagent can also be a run of another agent of the project, a helper with its own instructions, model and tools: a lead on a large model can hand lookups to a fast one, or a support agent can hand a refund to the one agent that holds the payment tool.

Give the helper `about`, what it is for in one line, at most 200 characters. Then name it in the other agent's `helpers`, by id, up to 8. `helpers` needs `subagents: server`, since a harness starts only copies of its own agent.

```ts
await orThrow(
  fella.PUT("/v1/agents/{id}/settings", {
    params: { path: { id: billingId } },
    body: {
      instructions: "Handle refunds and invoice questions.",
      about: "Refunds and invoice questions, with the payment tools.",
      tools: ["payments.refund"],
      daily_budget_usd: 5,
    },
  }),
);
await orThrow(
  fella.PUT("/v1/agents/{id}/settings", {
    params: { path: { id: supportId } },
    body: {
      instructions: "Answer customers' tickets.",
      subagents: "server",
      helpers: [billingId],
      daily_budget_usd: 5,
    },
  }),
);
```

```python
fella.revise_agent(
    billing_id,
    instructions="Handle refunds and invoice questions.",
    about="Refunds and invoice questions, with the payment tools.",
    tools=["payments.refund"],
    daily_budget_usd=5,
)
fella.revise_agent(
    support_id,
    instructions="Answer customers' tickets.",
    subagents="server",
    helpers=[billing_id],
    daily_budget_usd=5,
)
```

`subagent_run` then takes `agent`, one of the helpers' names, and its description lists each helper with its line; the model chooses. Leaving out `agent` hands the piece to the agent itself. The helper's run has the helper's settings: its instructions, model, harness and tools, which `tools` and `skills` narrow to some of the helper's own. It falls under the helper's limits and budgets, and counts toward the run's `max_subagents` and `tree_cost_usd`.

A helper may do what the agent itself cannot, so saving `helpers` needs the right to change agents, as any settings do. When the run that hands it a piece has read outside content, the helper's task is outside content too: a sending call of the helper's waits for a person's approval.

In the console, an agent's settings set its line and its helpers under Subagents, its page lists its helpers and the agents it helps, and a run's page names the agent of each subagent that is not its own.

## Limits

A subagent is a run, so every limit holds for it:

- **At once.** It takes a place under each [limit](runs-at-once.md#limits) its agent falls under: the agent, its profile, the server. The run waiting for it keeps its own place, so with an agent limited to one run at once, a subagent waits until the run ends, and its answer wakes the agent.
- **Budget.** It has its own run budget, and counts toward the agent's `daily_budget_usd` and `runs_per_day` and the project's [budgets](budgets.md). Its cost is added to the run's `tree_cost_usd`.
- **Depth.** One level: a subagent is not given `subagent_run`.
- **Trust.** A subagent that read outside content marks the run untrusted when its answer is given, as reading the content itself would.
- **Stop.** Stopping a run stops its subagents.

## Follow them

A subagent has `subagent: true` and its run's id in `parent_run_id`. List a run's subagents:

```ts
const { runs } = await orThrow(
  fella.GET("/v1/runs", { params: { query: { parent_run_id: runId } } }),
);
const subagents = runs.filter((r) => r.subagent);
```

```python
runs = fella.list_runs(parent_run_id=run_id)["runs"]
subagents = [r for r in runs if r["subagent"]]
```

In the console, a run's page lists its subagents with their state and cost, each a link to its own page, and a subagent's page links the run that started it.
