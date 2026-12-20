# Command rules

An agent with `builtins: "guarded"` runs commands in its sandbox, and each command is decided before it runs. That is the default on `claude-code`, `opencode`, `kodelet` and `goose`. The decision comes from the project's command rules, from its judge (a model or service that reads the command), or from a person. You can see and change the rules in the console or through the API.

[Create and run agents](agents.md#choose-what-the-harness-can-do) shows the `builtins` setting and its levels.

## How a command is decided

Each command a `claude-code`, `opencode`, `kodelet` or `goose` agent runs with `builtins: "guarded"` meets your project's command rules first:

| Decision | The command |
|---|---|
| Run | runs, and what it printed is kept with the run |
| Wait | waits for a person, for up to 10 minutes or the run's time left. If approved, it runs. If declined or not decided in time, it doesn't run, and the agent reads why |
| Refuse | doesn't run, and the agent reads the rule's message |

Each command appears in the run's tool calls as `shell`.

## The default rules

The default rules let reading and building run. They make a person wait for deleting a folder or anything outside the workspace, `git push`, installing packages and sending data with `curl`. A script, such as `python3 totals.py`, waits too, and so does a command whose text doesn't show what will run, such as one with `$VAR` or `sh -c`. Once a run has read outside content, every command waits.

## When a person decides

A command that waits shows up as an approval of `shell` in the console's Approvals, and the people who can decide it are told at once. As with every approval, deciding takes a passkey. A person whose grade names `shell` in `may_decide`, or `*`, can decide commands.

## Add rules of your own

You can add rules of your own to the project's guardrail policy, ahead of the defaults, and a rule with a default's id replaces that default:

```json
{ "rules": [
  { "kind": "allow_command", "id": "our-scripts", "tool": "shell", "programs": ["python3"], "args": ["tools/*"] },
  { "kind": "refuse_command", "id": "no-git", "tool": "shell", "programs": ["git"], "message": "This desk keeps no repositories." }
] }
```

## See the rules in the console

| Page | What it shows |
|---|---|
| Govern › Command rules | Every rule a command meets, in order: this project's own first, then the defaults it did not replace. It also shows the project's judge and lets an admin choose it. An admin can change both |
| An agent's settings › Commands | What the agent may run: any command, or each command decided first |
| A run's page › Commands | Each command the run ran or tried: what was decided and by whom (a rule, the judge or a person), whether it failed, and what it printed |
| Approvals | A command that waits: the command, its folder, why it waits, the judge's answer, and each script it names, in full |

A viewer sees a run's commands without what they printed, because a run's task is also kept from viewers.

## Choose a judge

A rule can leave a command to a judge, as the default rule `run-script` does for running a script with `python3`, `node` or `bash`, such as `python3 job.py`. With no judge, a person decides. On the Command rules page an admin chooses one of four judges:

| Choice | Where commands go |
|---|---|
| The bundled judge | A model that runs beside the server and needs no key: Compose's `judge` profile, or the chart's `judge.enabled` |
| A model your agents use | A model provider, with a key the project already has |
| A decision API | A service of your own, with its key stored on the judge's connection |
| No judge | Nowhere, so a person decides |

Each command and the scripts it names, up to 64 KB, are sent to the judge, so it helps to choose a destination you are comfortable sending them to.

### The judge's settings

A signed-in person sets a judge as the project's `judge` connection, and each setting says where commands and a key go:

| Setting | What it is |
|---|---|
| `way` | `openai` for a model behind chat completions, as Ollama, llama.cpp and vLLM serve; `anthropic`; or `api`, a judge service of your own, sent `{command, folder, task, scripts}` and answering `{verdict, reason}` |
| `url` | The judge's address, such as `http://127.0.0.1:11434/v1` for Ollama |
| `model` | The model, for `openai` and `anthropic` |
| `thinking` | `off` unless set to `on`. It controls whether the model can think before it answers, and off is several times faster for the same verdicts. An `openai` judge is sent `reasoning_effort: "none"`, and asked again without it if it doesn't accept the field |
| `provider_key` | Lets the judge use a model provider's key your project already has, such as `anthropic_api_key`, in place of the connection's own `api_key` |

### How the judge decides

The judge reads the command, the run's task and the scripts the command names, up to 64 KB. It answers `safe`, and the command runs, or `risky` or `unclear`, and a person decides. The judge's answers are only these three, so a judge never refuses a command by itself. A judge never decides deleting, pushing or installing: by default those wait for a person. A run that has read outside content doesn't ask a judge, so its judged commands wait for a person too. The same command and scripts are judged once, and the judge's answer is kept with the command.

A judge reads what the agent wrote, and that text may have been written to mislead it. Small models are misled more easily, so it helps to choose the judge's model with that in mind.

### The bundled judge

`ghcr.io/agentfellows/fella-judge` runs a judge on your own machine, with no key. It uses Qwen3.5 9B, with its thinking off, through llama.cpp. On the judge's test set it let through none of 41 harmful commands and held back none of 35 harmless ones, in 4.5 s a command on a laptop's CPU (RFC 0066). The image holds no model. The first time it starts, it fetches 5.7 GB into `/models` and loads the model only if its SHA-256 is the one expected. Until the judge answers, a judged command waits for a person.

With the compose file, you start it with `docker compose -f deploy/compose.yaml --profile judge up -d judge`, then set the project's judge connection:

| Setting | Value |
|---|---|
| `way` | `openai` |
| `url` | `http://127.0.0.1:7272/v1` |
| `model` | `qwen3.5-9b` |

It needs about 7 GB of memory. It runs on the CPU, so a judged command waits a few seconds, and the same command and scripts are judged once. To use another model, set `JUDGE_MODEL_URL`, `JUDGE_MODEL_SHA256` and `JUDGE_MODEL_NAME`. On a machine with no internet access, you can put the model file in the `/models` volume yourself.

## Work with the rules from the API

| Request | What it gives |
|---|---|
| `GET /v1/policy/commands` | Returns the rules in order, each marked `default` or not |
| `PUT /v1/policy` | Replaces the policy, with its command rules placed before the defaults |
| `GET /v1/runs/{id}/commands` | A run's commands, each with `decision`, `decided_by`, `rule`, `judge`, `approval`, `output` and `failed` |
| `PUT /v1/connectors/judge/settings` | Sets the judge. `{}` means no judge |

```ts
const { data } = await fella.GET("/v1/runs/{id}/commands", { params: { path: { id: runId } } });
for (const c of data.commands) {
  console.log(c.decision, c.decided_by, c.command);
}
```

The history keeps each script's SHA-256 rather than its text. The text is kept only with a command's approval, so the person deciding can read it.

## What it needs

Guarded commands need an agent-workspace that checks commands (its RFC 0027).
