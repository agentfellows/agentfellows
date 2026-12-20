# Split work across subagents

An agent can hand a piece of its task to a subagent: another run of the same agent, in a sandbox of its own, that does the piece and returns its answer. A task that splits, such as reading three pages and writing one summary, can then be done in parallel. Each piece is a run that you can follow, limit and pay for on its own.

## Before you start

You'll need an agent, as [Create and run agents](agents.md) shows, and the [SDK](sdk.md)'s client, `fella`. The examples use the agent's id, `agentId`.

## Choose who runs them

The setting `subagents` decides who runs an agent's subagents:

| `subagents` | A subagent is |
|---|---|
| `harness` | the harness's own subagent, inside the run: Claude Code's `Agent`, OpenCode's `task`, goose's `summon`. This is the default on those three harnesses |
| `server` | a run managed by the server, started with the tool `subagent_run`, in a sandbox of its own |
| `off` | no subagents are started, and the agent works alone. This is the default on any other harness |

Choose `server` when you want to spread an agent's work over several sandboxes. A harness's own subagents share the run's sandbox, its tools and its budget, and they have no page of their own. The server's subagents each run in a sandbox of their own, on any of the profile's [sandbox hosts](sandbox-hosts.md), with their own tool calls, cost and page, and they fall under every limit their agent falls under. On a hosted model, each one takes a few seconds longer to start than the harness's own, and it may cost more, because each begins with the agent's instructions and tools.

With `server` and `off`, the harness's own subagent tool is turned off at every level. `harness` is available only on `claude-code`, `opencode` and `goose`, and it gives the harness's subagent the tools the run's [`builtins`](agents.md#choose-what-the-harness-can-do) allow, and no more.

`max_subagents` sets how many of one run's subagents can be going at once. It takes a value from 1 to 10 and defaults to 3.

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

In the console, you can set both under **Subagents** on an agent's settings page.

| | `server` | `harness` |
|---|---|---|
| Sandbox | one for each subagent | the run's |
| Page, tool calls and cost | its own | the run's |
| Limits and budgets | each one it falls under, as for any run | the run's |
| Harnesses | all | `claude-code`, `opencode`, `goose` |

## Let the agent start subagents

A run of an agent with `subagents: server` is given the tool `subagent_run`:

| Argument | |
|---|---|
| `task` | What the subagent should do, up to 20,000 characters |
| `tools` | Optional. The tools it may call, each one a tool the run has. When left out, it gets the run's tools |
| `skills` | Optional. The skills it is given, each one a skill the run has. When left out, it gets the run's skills |

A subagent starts like any run of its agent, with the agent's instructions, notes and memory, plus the task. Nothing of the run's conversation is passed on, so the task needs to say everything the subagent should know. Files stay in each sandbox. A subagent returns its answer, or it can save a file to the project's [files](files.md).

The call waits for the subagent's answer, for up to 4½ minutes or the time the run has left:

| What happens | The call returns |
|---|---|
| The subagent ends in time | its `outcome` and `answer` |
| It waits for a place, because a limit it falls under is full | right away, with its `run_id` and `waiting_for` |
| The wait ends while it is still going | its `run_id` and `status` |

In the last two cases the answer arrives later. When the subagent ends, its agent is [woken](durable-runs.md#wake-an-agent-when-something-happens) on the run's lane with the subagent's outcome and answer. That is a new run with the run's labels, and it starts once the run has ended, since a lane runs one run at a time. A harness may call the tool several times at once, and the subagents then run side by side.

The call is turned away, with a reason the agent can read, when the run is itself a subagent, when `max_subagents` subagents are already going, when it names a tool or skill the run doesn't have, or when a new run wouldn't be accepted: a budget is spent, `runs_per_day` is reached, or a hold is in place.

A subagent started with its own `tools` has only those tools, and it doesn't get `subagent_run`.

## Hand pieces to other agents

A subagent can also be a run of another agent in the project: a helper with its own instructions, model and tools. For example, a lead agent on a large model can hand lookups to a fast one, or a support agent can hand a refund to the one agent that holds the payment tool.

Give the helper an `about`, a one-line description of what it is for, at most 200 characters. Then name it in the other agent's `helpers`, by id, up to 8. `helpers` needs `subagents: server`, since a harness starts only copies of its own agent.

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

`subagent_run` then takes an `agent` argument, which is one of the helpers' names, and its description lists each helper with its line, so the model can choose. If you leave out `agent`, the piece goes to the agent itself. The helper's run uses the helper's settings: its instructions, model, harness and tools, which `tools` and `skills` can narrow to some of the helper's own. It falls under the helper's limits and budgets, and it counts toward the run's `max_subagents` and `tree_cost_usd`.

A helper may be able to do things the agent itself can't, so saving `helpers` needs the right to change agents, as any settings do. When the run that hands a piece to a helper has read outside content, the helper's task counts as outside content too, so a sending call of the helper's waits for a person's approval.

In the console, an agent's settings hold its line and its helpers under Subagents. Its page lists its helpers and the agents it helps, and a run's page names the agent of each subagent that isn't the run's own agent.

## How limits apply

A subagent is a run, so every limit applies to it:

- **At once.** A subagent takes a place under each [limit](runs-at-once.md#limit-how-many-run-at-once) its agent falls under: the agent, its profile and the server. The run waiting for it keeps its own place, so with an agent limited to one run at once, a subagent waits until the run ends, and its answer then wakes the agent.
- **Budget.** A subagent has its own run budget, and it counts toward the agent's `daily_budget_usd` and `runs_per_day` and the project's [budgets](budgets.md). Its cost is added to the run's `tree_cost_usd`.
- **Depth.** Subagents go one level deep: a subagent isn't given `subagent_run`.
- **Trust.** When a subagent has read outside content, the run is marked untrusted as soon as the answer is given, just as if the run had read the content itself.
- **Stop.** Stopping a run stops its subagents.

## Follow them

A subagent has `subagent: true` and carries the id of the run that started it in `parent_run_id`. You can list a run's subagents like this:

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

In the console, a run's page lists its subagents with their state and cost, and each one links to its own page. A subagent's page links back to the run that started it.

## Next steps

- Let a conversation's next run start in the same sandbox with [warm sandboxes](warm-sandboxes.md), which can also carry a lead agent's work on after its subagents answer.
- Cap how many runs go at once with [limits](runs-at-once.md#limit-how-many-run-at-once).
- Spread sandboxes over several machines with [sandbox hosts](sandbox-hosts.md).
