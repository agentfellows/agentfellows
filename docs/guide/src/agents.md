# Create and run agents

An agent is a member of your project with instructions, a model, tools and a daily budget. Your application gives it a task, and the server runs the agent in a new sandbox, an isolated container where it can work with files and a shell. Below, you'll create an agent, choose what it can do, start a run and follow it to the end.

The sandbox comes from [Agent Workspace](workspace/introduction.md), which also runs on its own.

## Before you start

You'll need a running system, as the [Quickstart](quickstart.md) sets up, and the [SDK](sdk.md)'s client, `fella`. The [tutorial](tutorial.md) shows how to make the client.

## Create an agent

You can also make an agent from an *agent file*, its settings between `---` lines at the top and its instructions below, with `fella agents add FILE -c ~/my-desk/fella.toml`, or in the console, with **New agent** on the Agents page, and set its instructions, model and tools on the page that opens next. `fella agents help` lists the settings a file may have. In code, to create an agent, add a member of the kind `agent` and give it settings. The model comes from a provider profile, which names the service that runs the model.

```ts
const writer = await orThrow(
  fella.POST("/v1/members", { body: { kind: "agent", name: "Writer" } }),
);
const { profiles } = await orThrow(fella.GET("/v1/profiles"));

await orThrow(
  fella.PUT("/v1/agents/{id}/settings", {
    params: { path: { id: writer.id } },
    body: {
      instructions: "Write short, plain release notes.",
      profile_id: profiles[0].id,
      model: "claude-sonnet-5-5",
      harness: "talk",
      daily_budget_usd: 2,
      tools: [],
    },
  }),
);
```

```python
writer = fella.add_member(kind="agent", name="Writer")
profiles = fella.list_profiles()["profiles"]

fella.revise_agent(
    writer["id"],
    instructions="Write short, plain release notes.",
    profile_id=profiles[0].get("id"),
    model="claude-sonnet-5-5",
    harness="talk",
    daily_budget_usd=2,
    tools=[],
)
```

Each change to the settings makes a new revision, and you can list the revisions and restore any of them.

## Choose a harness

The harness is the program that drives the model. It decides whether the agent works in a sandbox:

| Harness | Sandbox | Good for |
|---|---|---|
| `talk` | None | Conversations and tool calls |
| `pi`, `opencode`, `claude-code`, `kodelet`, `goose` | Docker | Work with files and a shell |

The sandboxed harnesses need images. You build them once, in your `agent-workspace` folder, with `make image`.

On a server, the release's images are pulled for you when it starts, for every harness but `claude-code`. Claude Code is Anthropic's own program and is not open source, so we publish no image that holds it. To use the `claude-code` harness on a server, turn it on where your sandboxes run:

| Where | Setting |
|---|---|
| [Docker Compose](server.md) | `FELLA_CLAUDE_CODE=on` in `.env` |
| [The Helm chart](kubernetes.md) | `sandbox.claudeCode=true` |
| [Hosts on demand](sandbox-hosts.md#hosts-on-demand-on-hetzner-cloud) | `FELLA_HOST_CLAUDE_CODE=on` on the server |

The start then installs one fixed version of Claude Code from npm, so that machine needs to reach `registry.npmjs.org`. If it can't, the other harnesses are still ready, and the start tells you that Claude Code is missing. You can also build an image of your own that holds Claude Code and name it `agent-workspace/claude-code:latest` on that machine.

When your agents work for people outside your organization, please read Anthropic's [legal page](https://code.claude.com/docs/en/legal-and-compliance) first: it says what Anthropic asks of anyone who runs Claude Code for others.

An agent in a sandbox can reach the hosts listed in its `hosts` setting, such as `github.com` or `*.example.com`, and no others.

## Choose what the harness can do

The setting `builtins` sets what an agent's harness can do besides calling your project's tools:

| `builtins` | The harness can |
|---|---|
| `none` | call the project's tools only |
| `files` | also read and write files in its workspace |
| `guarded` | also run commands, each decided first |
| `shell` | also run any command, which is recorded but not stopped |

When you leave `builtins` out, it is `guarded` on `claude-code`, `opencode`, `kodelet` and `goose`, and `shell` on `pi`. `pi` reaches the project's tools through its shell, so `shell` is the only level it takes. At every level the harness loads only the project's MCP service and none of its own settings.

With `guarded`, each command the agent runs in its sandbox is decided before it runs: by your project's rules, by a judge, or by a person. The default rules let reading and building run, and they make a person decide on deleting, pushing and installing. [Command rules](command-rules.md) explains the decisions, the defaults, your own rules and the judge.

Guarded commands need an agent-workspace that checks commands (its RFC 0027), and the `builtins` levels need one that has its RFC 0029.

## Start a run

A run is one piece of work by one agent, from a task to an answer:

```ts
const run = await orThrow(
  fella.POST("/v1/runs", {
    body: {
      agent_id: writer.id,
      task: "Write the notes for version 2.4: faster search, dark mode.",
      labels: ["release:2.4"],
      budget_usd: 0.5,
    },
  }),
);
```

```python
run = fella.request_run(
    agent_id=writer["id"],
    task="Write the notes for version 2.4: faster search, dark mode.",
    labels=["release:2.4"],
    budget_usd=0.5,
)
```

The server checks the agent's limits first. The run is then `queued`, or `ended` with the outcome `blocked` and the reason.

You can shape a run with these fields:

| Field | What it does |
|---|---|
| `labels` | Groups runs for lists and [budgets](budgets.md) |
| `budget_usd` | The most this run can spend |
| `run_minutes` | The most time it can take |
| `tools`, `skills` | A smaller set of tools or skills than the agent has |
| `inputs` | Files for the run |
| `lane`, `priority` | When it starts. [Run work side by side](runs-at-once.md) explains both |

## Follow a run

You can read a run's state and its events at any time:

```ts
const { events } = await orThrow(
  fella.GET("/v1/runs/{id}/events", { params: { path: { id: run.id } } }),
);
const now = await orThrow(fella.GET("/v1/runs/{id}", { params: { path: { id: run.id } } }));
console.log(now.status, now.outcome, now.answer, now.cost_usd, events.length);
```

```python
events = fella.get_run_events(run["id"])["events"]
now = fella.get_run(run["id"])
print(now["status"], now["outcome"], now["answer"], now["cost_usd"], len(events))
```

When a run ends, its outcome says how:

| Outcome | Meaning |
|---|---|
| `done` | The agent finished |
| `failed` | The run failed |
| `blocked` | Pre-flight kept it from starting, because of a hold, a budget or a limit |
| `cancelled` | Someone stopped it |
| `budget_exceeded`, `timed_out` | The run reached its budget or time limit |
| `guardrail` | A [rule](approvals.md#check-tool-calls-with-rules) stopped it |
| `interrupted` | The run's session was lost |

## Wait for a run to end

`GET /v1/runs/{id}/ag-ui` with `wait` holds the request until the run has more events, for up to 30 seconds, so a loop can wait without asking too often. When the run has ended, you can read it:

```ts
let known = 0;
for (let ended = false; !ended; ) {
  const page = await orThrow(
    fella.GET("/v1/runs/{id}/ag-ui", {
      params: { path: { id: run.id }, query: { known, wait: 30 } },
    }),
  );
  known = page.events.length;
  ended = page.ended;
}
const finished = await orThrow(fella.GET("/v1/runs/{id}", { params: { path: { id: run.id } } }));
console.log(finished.outcome, finished.answer);
```

```python
known = 0
ended = False
while not ended:
    page = fella.run_ag_ui(run["id"], known=known, wait=30)
    known = len(page["events"])
    ended = page["ended"]
finished = fella.get_run(run["id"])
print(finished["outcome"], finished["answer"])
```

`answer` is the agent's final reply. A run that waits for a person's decision ends its events with an interrupt, which [Run events](show-runs.md#when-a-person-must-decide) describes.

## Stop a run

`POST /v1/runs/{id}/stop` stops a run. Its outcome is then `cancelled`.

## Next steps

- Give the agent [tools](tools.md), and require a person's [approval](approvals.md) for the sensitive ones.
- Give it [skills](skills.md): folders of instructions for one kind of task.
- Start runs from events, schedules and signals with [durable runs](durable-runs.md).
- Show a run on your page as it happens with [run events](show-runs.md).
- Let the agent show a choice, a plan or a table, and hear the person's answer, with [canvases](canvas.md).

Reference: [Sandboxed agents API](api/agents.md).
