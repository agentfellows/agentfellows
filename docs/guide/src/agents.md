# Sandboxed agents

An agent has instructions, a model, tools and a daily budget. Your application gives it a task, and the server runs it in a new sandbox, an isolated container.

The sandbox comes from [Agent Workspace](workspace/introduction.md), which also runs on its own.

The examples use the [SDK](sdk.md)'s client, `fella`.

## Creating an agent

To create an agent, add a member of the kind `agent` and give it settings. The model is served by a provider profile, which names the service that runs the agent.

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

## Choosing a harness

The harness is the program that drives the model.

| Harness | Sandbox | Good for |
|---|---|---|
| `talk` | None | Conversations and tool calls |
| `pi`, `opencode`, `claude-code`, `kodelet`, `goose` | Docker | Work with files and a shell |

The sandboxed harnesses need images. You build them once, in your `agent-workspace` folder, with `make image`.

An agent in a sandbox can reach the hosts listed in its `hosts` setting, such as `github.com` or `*.example.com`, and no others.

### Choosing what the harness can do

`builtins` sets what an agent's harness can do besides calling your project's tools:

| `builtins` | The harness can |
|---|---|
| `none` | call the project's tools only |
| `files` | also read and write files in its workspace |
| `guarded` | also run commands, each decided first |
| `shell` | also run any command, which is recorded but not stopped |

When `builtins` is left out, it is `guarded` on `claude-code`, `opencode`, `kodelet` and `goose`, and `shell` on `pi`. `pi` reaches the project's tools through its shell, so `shell` is the only level it takes. At every level the harness loads only the project's MCP service and none of its own settings.

### Checking the commands an agent runs

With `builtins: "guarded"`, each command that a `claude-code`, `opencode`, `kodelet` or `goose` agent runs in its sandbox is decided first, by your project's command rules:

| Decision | The command |
|---|---|
| Run | runs, and what it printed is kept with the run |
| Wait | waits for a person, for up to 10 minutes or the run's time left. If approved, it runs. If declined or not decided in time, it doesn't run, and the agent reads why |
| Refuse | doesn't run, and the agent reads the rule's message |

The default rules let reading and building run. They make a person wait for deleting a folder or anything outside the workspace, `git push`, installing packages and sending data with `curl`. A script, such as `python3 totals.py`, waits too, and so does a command whose text doesn't show what will run, such as one with `$VAR` or `sh -c`. Once a run has read outside content, every command waits. Each command appears in the run's tool calls as `shell`.

A command that waits shows up as an approval of `shell` in the console's Approvals, and the people who can decide it are told at once. As with every approval, deciding takes a passkey. A person whose grade names `shell` in `may_decide`, or `*`, can decide commands.

The console shows the rules, a run's commands and the judge, and [Command rules](command-rules.md) describes them. You can add rules of your own to the project's guardrail policy, ahead of the defaults, and a rule with a default's id replaces that default:

```json
{ "rules": [
  { "kind": "allow_command", "id": "our-scripts", "tool": "shell", "programs": ["python3"], "args": ["tools/*"] },
  { "kind": "refuse_command", "id": "no-git", "tool": "shell", "programs": ["git"], "message": "This desk keeps no repositories." }
] }
```

#### A judge for scripts

A rule can leave a command to a judge, as the default rule does for running a script with `python3`, `node` or `bash`. With no judge, a person decides. A signed-in person sets a judge as the project's `judge` connection, and each setting says where commands and a key go:

| Setting | What it is |
|---|---|
| `way` | `openai` for a model behind chat completions, as Ollama, llama.cpp and vLLM serve; `anthropic`; or `api`, a judge service of your own, sent `{command, folder, task, scripts}` and answering `{verdict, reason}` |
| `url` | The judge's address, such as `http://127.0.0.1:11434/v1` for Ollama |
| `model` | The model, for `openai` and `anthropic` |
| `thinking` | `off` unless set to `on`. It controls whether the model can think before it answers, and off is several times faster for the same verdicts. An `openai` judge is sent `reasoning_effort: "none"`, and asked again without it if it doesn't accept the field |
| `provider_key` | Lets the judge use a model provider's key your project already has, such as `anthropic_api_key`, in place of the connection's own `api_key` |

The judge reads the command, the run's task and the scripts the command names, up to 64 KB. It answers `safe`, and the command runs, or `risky` or `unclear`, and a person decides. The judge's answers are only these three, so a judge never refuses a command by itself. A judge never decides deleting, pushing or installing: by default those wait for a person. A run that has read outside content doesn't ask a judge, so its judged commands wait for a person too. The same command and scripts are judged once, and the judge's answer is kept with the command.

A judge reads what the agent wrote, and that text may have been written to mislead it. Small models are misled more easily, so it helps to choose the judge's model with that in mind.

##### The bundled judge

`ghcr.io/agentfellows/fella-judge` runs a judge on your own machine, with no key. It uses Qwen3.5 9B, with its thinking off, through llama.cpp. On the judge's test set it let through none of 41 harmful commands and held back none of 35 harmless ones, in 4.5 s a command on a laptop's CPU (RFC 0066). The image holds no model. The first time it starts, it fetches 5.7 GB into `/models` and loads the model only if its SHA-256 is the one expected. Until the judge answers, a judged command waits for a person.

With the compose file, you start it with `docker compose -f deploy/compose.yaml --profile judge up -d judge`, then set the project's judge connection:

| Setting | Value |
|---|---|
| `way` | `openai` |
| `url` | `http://127.0.0.1:7272/v1` |
| `model` | `qwen3.5-9b` |

It needs about 7 GB of memory. It runs on the CPU, so a judged command waits a few seconds, and the same command and scripts are judged once. To use another model, set `JUDGE_MODEL_URL`, `JUDGE_MODEL_SHA256` and `JUDGE_MODEL_NAME`. On a machine with no internet access, put the model file in the `/models` volume yourself.

Guarded commands need an agent-workspace that checks commands (its RFC 0027), and the `builtins` levels need one that has its RFC 0029.

## Asking for a run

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

| Field | What it does |
|---|---|
| `labels` | Groups runs for lists and [budgets](budgets.md) |
| `budget_usd` | The most this run can spend |
| `run_minutes` | The most time it can take |
| `tools`, `skills` | A smaller set of tools or skills than the agent has |
| `inputs` | Files for the run |
| `lane`, `priority` | When it starts. [Concurrent runs](runs-at-once.md) explains both |

## Following a run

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

| Outcome | Meaning |
|---|---|
| `done` | The agent finished |
| `failed` | The run failed |
| `blocked` | Pre-flight kept it from starting, because of a hold, a budget or a limit |
| `cancelled` | Someone stopped it |
| `budget_exceeded`, `timed_out` | The run reached its budget or time limit |
| `guardrail` | A [rule](approvals.md#rules) stopped it |
| `interrupted` | The run's session was lost |

`POST /v1/runs/{id}/stop` stops a run.

## Waiting for a run to end

`GET /v1/runs/{id}/ag-ui` with `wait` holds the request until the run has more events, for up to 30 seconds, so a loop can wait without polling hard. When the run has ended, read it:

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

## Skills

A skill is a folder of instructions for one kind of task, with a `SKILL.md`. You save it to the project's library, then name it in an agent's `skills`.

```ts
await orThrow(
  fella.PUT("/v1/skills/{name}", {
    params: { path: { name: "release-notes" } },
    body: {
      files: [
        {
          path: "SKILL.md",
          text: "---\nname: release-notes\ndescription: How we write release notes\n---\n\nOne line for each change.",
        },
      ],
    },
  }),
);
```

```python
fella.save_skill(
    "release-notes",
    files=[
        {
            "path": "SKILL.md",
            "text": "---\nname: release-notes\ndescription: How we write release notes\n---\n\nOne line for each change.",
        }
    ],
)
```

[Skills & plugins](skills.md) covers versions, skills in the project's files, and plugins from Tuff packs.

Reference: [Sandboxed agents API](api/agents.md).
