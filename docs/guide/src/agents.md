# Sandboxed agents

An agent has instructions, a model, tools and a daily budget. Your application gives it a task, and the server runs it in a new sandbox.

The sandbox is [Agent Workspace](workspace/introduction.md), which also runs on its own.

The examples use the [SDK](sdk.md)'s client, `fella`.

## Make an agent

Add a member of the kind `agent`, then give it settings. The model is served by a provider profile, which names the service that runs the agent.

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

Each change to the settings makes a new revision. You can list the revisions and restore one.

## Choose a harness

The harness is the program that drives the model.

| Harness | Sandbox | Use it for |
|---|---|---|
| `talk` | None | Conversations and tool calls |
| `pi`, `opencode`, `claude-code`, `kodelet`, `goose` | Docker | Work with files and a shell |

The sandboxed harnesses need images. Build them once, in your `agent-workspace` folder: `make image`.

An agent in a sandbox reaches only the hosts in its `hosts` setting, such as `github.com` or `*.example.com`.

### Choose what its harness may do

`builtins` sets what an agent's harness may do besides calling your project's tools:

| `builtins` | The harness may |
|---|---|
| `none` | call the project's tools only |
| `files` | also read and write files in its workspace |
| `guarded` | also run commands, each decided first |
| `shell` | also run any command, recorded but never stopped |

Absent, it is `guarded` on `claude-code`, `opencode`, `kodelet` and `goose`, and `shell` on `pi`, which reaches the project's tools through its shell and takes only `shell`. At every level the harness loads only the project's MCP service and no settings of its own.

### Check the commands it runs

With `builtins: "guarded"`, each command a `claude-code`, `opencode`, `kodelet` or `goose` agent runs in its sandbox is decided first, by your project's command rules:

| Decision | The command |
|---|---|
| Run | runs, and what it printed is kept with the run |
| Wait | waits for a person, up to 10 minutes or the run's time left. Approved, it runs; declined or not decided in time, it does not run, and the agent reads why |
| Refuse | does not run; the agent reads the rule's message |

Default rules let reading and building run, and make deleting a folder or outside the workspace, `git push`, installing packages and sending data with `curl` wait. A script, such as `python3 totals.py`, waits too. A command whose text does not show what runs, such as one with `$VAR` or `sh -c`, waits. After a run reads outside content, every command waits. Each command is in the run's tool calls as `shell`.

A command that waits is an approval of `shell` in the console's Approvals, and the people who may decide it are told at once. Deciding takes a passkey, as for every approval. A person whose grade names `shell` in `may_decide`, or `*`, may decide commands.

The console shows the rules, a run's commands and the judge: see [Command rules](command-rules.md). Add rules of your own to the project's guardrail policy, before the defaults. A rule with a default's id replaces it:

```json
{ "rules": [
  { "kind": "allow_command", "id": "our-scripts", "tool": "shell", "programs": ["python3"], "args": ["tools/*"] },
  { "kind": "refuse_command", "id": "no-git", "tool": "shell", "programs": ["git"], "message": "This desk keeps no repositories." }
] }
```

#### A judge for scripts

A rule may leave a command to a judge, as the default rule does for running a script with `python3`, `node` or `bash`. With no judge, a person decides it. Set a judge as the project's `judge` connection, as a person signed in; each setting says where commands and a key go:

| Setting | What it is |
|---|---|
| `way` | `openai` for a model behind chat completions, as Ollama, llama.cpp and vLLM serve; `anthropic`; or `api`, a judge service of your own, sent `{command, folder, task, scripts}` and answering `{verdict, reason}` |
| `url` | Its address, such as `http://127.0.0.1:11434/v1` for Ollama |
| `model` | The model, for `openai` and `anthropic` |
| `thinking` | `off`, unless set to `on`: whether the model may think before it answers. Off is several times faster for the same verdicts. An `openai` judge is sent `reasoning_effort: "none"`, and asked again without it if it refuses the field |
| `provider_key` | To use a model provider's key your project has, such as `anthropic_api_key`, in place of the connection's own `api_key` |

The judge reads the command, the run's task and the scripts the command names, up to 64 KB. It answers `safe`, and the command runs, or `risky` or `unclear`, and a person decides. It never refuses. Deleting, pushing and installing are never a judge's. A run that read outside content asks no judge. The same command and scripts are judged once. The judge's answer is kept with the command.

A judge reads what the agent wrote, which may be written to mislead it. Small models are misled more easily.

##### The bundled judge

`ghcr.io/agentfellows/fella-judge` runs a judge on your own machine, with no key: Qwen3.5 9B, with its thinking off, through llama.cpp. On the judge's test set it let through none of 41 harmful commands and held back none of 35 harmless ones, in 4.5 s a command on a laptop's CPU (RFC 0066). The image holds no model: the first time it starts it fetches 5.7 GB into `/models` and loads it only if its SHA-256 is the one expected. Until it answers, a judged command waits for a person.

With the compose file, start it with `docker compose -f deploy/compose.yaml --profile judge up -d judge`, then set the project's judge connection:

| Setting | Value |
|---|---|
| `way` | `openai` |
| `url` | `http://127.0.0.1:7272/v1` |
| `model` | `qwen3.5-9b` |

It needs about 7 GB of memory. It runs on the CPU, so a judged command waits a few seconds; the same command and scripts are judged once. Another model: set `JUDGE_MODEL_URL`, `JUDGE_MODEL_SHA256` and `JUDGE_MODEL_NAME`. A machine with no way out: put the file in the `/models` volume yourself.

Guarded commands need an agent-workspace that checks commands (its RFC 0027), and the levels one that has its RFC 0029.

## Ask for a run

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
| `budget_usd` | The most this run may spend |
| `run_minutes` | The most time it may take |
| `tools`, `skills` | Fewer tools or skills than the agent has |
| `inputs` | Files for the run |
| `lane`, `priority` | When it starts. See [concurrent runs](runs-at-once.md) |

## Follow it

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
| `failed` | It failed |
| `blocked` | Pre-flight kept it from starting: a hold, a budget or a limit |
| `cancelled` | Someone stopped it |
| `budget_exceeded`, `timed_out` | It reached its budget or time limit |
| `guardrail` | A [rule](approvals.md#rules) stopped it |
| `interrupted` | Its session was lost |

`POST /v1/runs/{id}/stop` stops a run.

## Wait for it to end

`GET /v1/runs/{id}/ag-ui` with `wait` holds the request until the run has more events, for up to 30 seconds, so a loop waits without polling hard. Then read the run:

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

`answer` is the agent's final reply. A run that waits for a person's decision ends its events with an interrupt: see [Run events](show-runs.md#when-a-person-must-decide).

## Skills

A skill is a folder of instructions for one kind of task, with a `SKILL.md`. Save it to the project's library, then name it in an agent's `skills`.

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

Versions, skills in the project's files, and plugins from Tuff packs: [Skills & plugins](skills.md).

Reference: [Sandboxed agents API](api/agents.md).
