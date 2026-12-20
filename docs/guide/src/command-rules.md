# Guard shell commands

Guarded commands let an agent use a shell in its sandbox while you stay in control of what it runs. Before each command runs, it is checked: your project's command rules decide most commands at once, a judge (an LLM or a service of your own) can read the ones that need a closer look, and a person decides the rest with a passkey.

Guarded commands are on when an agent's `builtins` setting is `guarded`. That is the default on `claude-code`, `opencode`, `kodelet` and `goose`. [Create and run agents](agents.md#choose-what-the-harness-can-do) shows the `builtins` setting and its levels.

## How a command is decided

A command line can hold several commands, such as `cd src && make`. Each one is checked against the rules in order, your project's own rules first and then the defaults, and the first rule that matches decides it:

| Decision | What happens to the command |
|---|---|
| Run | It runs, and what it printed is kept with the run |
| Judge | A judge reads it. If the judge answers `safe`, it runs; otherwise a person decides |
| Wait | It waits for a person, for up to 10 minutes or the run's time left. If approved, it runs. If declined or not decided in time, it doesn't run, and the agent reads why |
| Refuse | It doesn't run, and the agent reads the rule's message |

The whole line then takes the strictest of its commands' decisions, from the least strict to the most: run, judge, wait, refuse. A command that no rule matches waits for a person, and so does a command whose text doesn't show what will run, such as one with `$VAR` or `sh -c`. Once a run has read outside content, every command waits.

Each command appears in the run's tool calls as `shell`.

## The default rules

Every project starts with these rules. They let everyday reading, file work and building run, and they send the risky commands to a person:

| Rule | Commands | Decision |
|---|---|---|
| `delete-recursive` | `rm` with a recursive flag, such as `rm -rf` | Wait |
| `delete-outside` | `rm`, `rmdir`, `shred` or `truncate` on a path outside the workspace, such as `/etc` or `../` | Wait |
| `find-runs-or-deletes` | `find` with `-delete`, `-exec` or `-ok` | Wait |
| `disk` | Any use of `dd`, `mkfs`, `shred`, `fdisk`, `mount` or `umount` | Wait |
| `git-push` | `git push` | Wait |
| `install` | Adding or removing packages: `pip`, `uv`, `npm`, `pnpm`, `yarn`, `bun`, `cargo`, `gem` or `go` with `install`, `i`, `add`, `ci`, `uninstall` or `remove` | Wait |
| `system-packages` | Any use of `apt`, `apt-get`, `apk`, `dnf`, `yum` or `brew` | Wait |
| `send-data` | `curl` sending data, such as `-d`, `-F`, `-T` or `-X` | Wait |
| `send-data-wget` | `wget` sending data, such as `--post` or `--method` | Wait |
| `run-script` | Running a script with `python`, `node`, `bash` and similar, such as `python3 totals.py` | Judge |
| `read` | Reading, such as `ls`, `cat`, `grep`, `find`, `jq` and `diff` | Run |
| `files` | Working with files in the workspace, such as `cd`, `mkdir`, `cp`, `mv` and `tar` | Run |
| `fetch` | Fetching with `curl` or `wget` | Run |
| `build` | Building and testing, such as `git`, `make`, `cargo`, `npm`, `pytest` and `tsc` | Run |

Because the first matching rule decides, `rm -r build` waits under `delete-recursive` even though `files` lets `rm` run, `git push` waits even though `build` lets `git` run, and `npm install` waits while `npm test` runs.

## Add rules of your own

Your own rules go in the project's guardrail policy, ahead of the defaults. A rule with a default's id replaces that default. Each rule has these fields:

| Field | What it means |
|---|---|
| `kind` | `allow_command`, `judge_command`, `wait_command` or `refuse_command` |
| `id` | The rule's name, shown wherever it decides a command |
| `tool` | The shell tool it applies to: `shell` |
| `programs` | The programs it matches, where `*` stands for any text, such as `python3` or `*.py` |
| `subcommands` | Optional. It matches only when the first argument that isn't a flag is one of these, such as `push` in `git push` |
| `args` | Optional. It matches only when one of the arguments matches one of these patterns, such as `-*r*` for `-rf` |
| `message` | Optional. What the agent reads when the rule refuses a command |

For example, these two rules let the agent run your project's scripts without a judge, and keep it away from `git` altogether:

```json
{ "rules": [
  { "kind": "allow_command", "id": "our-scripts", "tool": "shell", "programs": ["python3"], "args": ["tools/*"] },
  { "kind": "refuse_command", "id": "no-git", "tool": "shell", "programs": ["git"], "message": "This desk keeps no repositories." }
] }
```

## Decide a waiting command

A command that waits shows up as an approval of `shell` in the console's Approvals, and the people who can decide it are told at once. The approval shows the command, its folder, why it waits, the judge's answer and each script it names, in full. As with every approval, deciding takes a passkey. A person whose grade names `shell` in `may_decide`, or `*`, can decide commands.

## Choose a judge

A judge reads the commands that a `judge_command` rule sends to it, such as scripts under the default rule `run-script`. With no judge, a person decides those commands too. On the console's Command rules page, an admin chooses one of four judges:

| Choice | Where commands go |
|---|---|
| The bundled judge | A model that runs beside the server and needs no key: Compose's `judge` profile, or the chart's `judge.enabled` |
| A model your agents use | A model provider, with a key the project already has |
| A decision API | A service of your own, with its key stored on the judge's connection |
| No judge | Nowhere, so a person decides |

Each command and the scripts it names, up to 64 KB, are sent to the judge, so it helps to choose a destination you are comfortable sending them to.

### How the judge decides

The judge reads the command, the run's task and the scripts the command names, up to 64 KB. It answers `safe`, and the command runs, or `risky` or `unclear`, and a person decides. The judge's answers are only these three, so a judge never refuses a command by itself.

A few things are always left to a person:

- **Deleting, pushing and installing.** The default rules send these to a person, never to the judge.
- **Runs that read outside content.** Such a run doesn't ask a judge, so its judged commands wait for a person.

The same command and scripts are judged once, and the judge's answer is kept with the command.

A judge reads what the agent wrote, and that text may have been written to mislead it. Small models are misled more easily, so it helps to choose the judge's model with that in mind.

### The judge's settings

A signed-in person sets a judge as the project's `judge` connection. Each setting says where commands go, and with which key:

| Setting | What it is |
|---|---|
| `way` | `openai` for a model behind chat completions, as Ollama, llama.cpp and vLLM serve; `anthropic`; or `api`, a judge service of your own |
| `url` | The judge's address, such as `http://127.0.0.1:11434/v1` for Ollama |
| `model` | The model, for `openai` and `anthropic` |
| `thinking` | `off` unless set to `on`: whether the model can think before it answers |
| `provider_key` | A model provider's key your project already has, such as `anthropic_api_key`, used in place of the connection's own `api_key` |

A few details on these settings:

- **`api`** is sent `{command, folder, task, scripts}` and answers `{verdict, reason}`.
- **`thinking` off** is several times faster for the same verdicts. An `openai` judge is sent `reasoning_effort: "none"`, and asked again without it if it doesn't accept the field.

### Run the bundled judge

`ghcr.io/agentfellows/fella-judge` runs a judge on your own machine, with no key. It uses Qwen3.5 9B, with its thinking off, through llama.cpp. On the judge's test set it let through none of 41 harmful commands and held back none of 35 harmless ones, in 4.5 s a command on a laptop's CPU (RFC 0066).

With the compose file, you can start it like this:

```sh
docker compose -f deploy/compose.yaml --profile judge up -d judge
```

Then set the project's judge connection:

| Setting | Value |
|---|---|
| `way` | `openai` |
| `url` | `http://127.0.0.1:7272/v1` |
| `model` | `qwen3.5-9b` |

What to expect:

- **Memory and speed.** It needs about 7 GB of memory. It runs on the CPU, so a judged command waits a few seconds, and the same command and scripts are judged once.
- **The model.** The image holds no model. The first time it starts, it fetches 5.7 GB into `/models` and loads the model only if its SHA-256 is the one expected. Until the judge answers, a judged command waits for a person.
- **Another model.** Set `JUDGE_MODEL_URL`, `JUDGE_MODEL_SHA256` and `JUDGE_MODEL_NAME`.
- **No internet access.** You can put the model file in the `/models` volume yourself.

## See commands in the console

| Page | What it shows |
|---|---|
| Govern › Command rules | Every rule a command meets, in order: this project's own first, then the defaults it did not replace. It also shows the project's judge and lets an admin choose it. An admin can change both |
| An agent's settings › Commands | What the agent may run: any command, or each command decided first |
| A run's page › Commands | Each command the run ran or tried: what was decided and by whom (a rule, the judge or a person), whether it failed, and what it printed |
| Approvals | A command that waits: the command, its folder, why it waits, the judge's answer, and each script it names, in full |

A viewer sees a run's commands without what they printed, because a run's task is also kept from viewers.

## Work with the rules from the API

| Request | What it gives |
|---|---|
| `GET /v1/policy/commands` | The rules in order, each marked `default` or not |
| `PUT /v1/policy` | Replaces the policy, with its command rules placed before the defaults |
| `GET /v1/runs/{id}/commands` | A run's commands, each with `decision`, `decided_by`, `rule`, `judge`, `approval`, `output` and `failed` |
| `PUT /v1/connectors/judge/settings` | Sets the judge. `{}` means no judge |

For example, to list what a run's commands were and who decided them:

```ts
const { data } = await fella.GET("/v1/runs/{id}/commands", { params: { path: { id: runId } } });
for (const c of data.commands) {
  console.log(c.decision, c.decided_by, c.command);
}
```

The history keeps each script's SHA-256 rather than its text. The text is kept only with a command's approval, so the person deciding can read it.

## What it needs

Guarded commands need an agent-workspace that checks commands (its RFC 0027).

## Next steps

- Require a person's [approval](approvals.md) for sensitive tool calls, as well as commands.
- See every decision afterwards in the [audit trail](audit-log.md).
