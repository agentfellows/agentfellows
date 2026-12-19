# Command rules

An agent with `builtins: "guarded"`, the default on Claude Code, OpenCode and Kodelet, runs commands in its sandbox, and each command is decided before it runs. The decision comes from the project's command rules, from its judge (a model or service that reads the command), or from a person. [Agents](agents.md#checking-the-commands-an-agent-runs) lists the settings. The console and the API let you see and change them.

## In the console

| Page | What it shows |
|---|---|
| Govern › Command rules | Every rule a command meets, in order: this project's own first, then the defaults it did not replace. It also shows the project's judge and lets an admin choose it. An admin can change both |
| An agent's settings › Commands | What the agent may run: any command, or each command decided first |
| A run's page › Commands | Each command the run ran or tried: what was decided and by whom (a rule, the judge or a person), whether it failed, and what it printed |
| Approvals | A command that waits: the command, its folder, why it waits, the judge's answer, and each script it names, in full |

A viewer sees a run's commands without what they printed, because a run's task is also kept from viewers.

## Choosing a judge

A rule can leave a command to a judge, as the default rule `run-script` does for `python3 job.py`. On the Command rules page an admin chooses one of four judges:

| Choice | Where commands go |
|---|---|
| The bundled judge | A model that runs beside the server and needs no key: Compose's `judge` profile, or the chart's `judge.enabled` |
| A model your agents use | A model provider, with a key the project already has |
| A decision API | A service of your own, with its key stored on the judge's connection |
| No judge | Nowhere, so a person decides |

Each command and the scripts it names, up to 64 KB, are sent to the judge, so choose a destination you are comfortable sending them to.

## From the API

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
