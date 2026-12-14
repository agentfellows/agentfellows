# Command rules

An agent with `builtins: "guarded"`, the default on Claude Code, OpenCode and Kodelet, runs commands in its sandbox, and each command is decided before it runs: by the project's command rules, by its judge, or by a person. [Agents](agents.md#check-the-commands-it-runs) gives the settings. This page is where they are seen and changed.

## In the console

| Page | What it shows |
|---|---|
| Govern › Command rules | Every rule a command meets, in order: this project's own, then the defaults it did not replace. The project's judge, and choosing it. An admin changes both |
| An agent's settings › Commands | What it may run: any command, or each command decided first |
| A run's page › Commands | Each command it ran or tried: what was decided, by a rule, the judge or a person, whether it failed, and what it printed |
| Approvals | A command that waits: the command, its folder, why it waits, the judge's answer, and each script it names, in full |

A viewer sees a run's commands without what they printed, as a run's task is withheld from them.

## Choosing a judge

A rule may leave a command to a judge, as the default rule `run-script` does for `python3 job.py`. On the Command rules page an admin chooses one of four:

| Choice | Where commands go |
|---|---|
| The bundled judge | A model beside the server, with no key: Compose's `judge` profile, or the chart's `judge.enabled` |
| A model your agents use | A model provider, with a key the project already has |
| A decision API | A service of your own, with its key on the judge's connection |
| No judge | Nowhere: a person decides |

Each command and the scripts it names, up to 64 KB, are sent to the judge. Choose where that may go.

## From the API

| Request | What it gives |
|---|---|
| `GET /v1/policy/commands` | The rules, in order, each marked `default` or not |
| `PUT /v1/policy` | Replaces the policy; its command rules come before the defaults |
| `GET /v1/runs/{id}/commands` | A run's commands, each with `decision`, `decided_by`, `rule`, `judge`, `approval`, `output` and `failed` |
| `PUT /v1/connectors/judge/settings` | The judge. `{}` is no judge |

```ts
const { data } = await fella.GET("/v1/runs/{id}/commands", { params: { path: { id: runId } } });
for (const c of data.commands) {
  console.log(c.decision, c.decided_by, c.command);
}
```

The history keeps each script's SHA-256, never its text. The text is kept only with a command's approval, for the person deciding it.
