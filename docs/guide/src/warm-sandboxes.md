# Keep sandboxes warm

Each run starts in a sandbox. With a warm sandbox, the sandbox a run used is kept for a few minutes after the run ends, and the next run of the same conversation starts there. That run skips the sandbox's start-up, and it finds the files the previous run left behind: a file that was written, a repository that was cloned, a package that was installed.

The harness starts again for each run, with the prompt the server builds for that run, including the conversation. Each run keeps its own tokens, tools, budget, time limit, page and audit trail.

## Before you start

You'll need an agent with a sandboxed harness, as [Create and run agents](agents.md#choose-a-harness) shows, and the [SDK](sdk.md)'s client, `fella`. The examples use the agent's id, `agentId`.

## Turn on warm sandboxes

The setting `warm` is the number of quiet minutes a sandbox is kept after a run. It takes a value from 0 to 30, and it is 5 when you leave it out. A value of 0 keeps no sandboxes.

`warm_for` says which runs share a sandbox:

| `warm_for` | The next run that takes the sandbox |
|---|---|
| `conversations` | the next run of the same [conversation](memory.md#keep-a-conversation-going): the same agent and the same `thread:` label. This is the default |
| `trees` | the agent's next run on the same lane, woken with a [subagent](subagents.md)'s answer, so a lead agent carries on where its last run left off |

You can give both to keep sandboxes for both. Any other run starts in a sandbox of its own and leaves none behind, so unrelated tasks never share files.

```ts
await orThrow(
  fella.PUT("/v1/agents/{id}/settings", {
    params: { path: { id: agentId } },
    body: {
      instructions: "Help with the repository the person names.",
      warm: 10,
      warm_for: ["conversations"],
      daily_budget_usd: 5,
    },
  }),
);
```

```python
fella.revise_agent(
    agent_id,
    instructions="Help with the repository the person names.",
    warm=10,
    warm_for=["conversations"],
    daily_budget_usd=5,
)
```

In the console, you can set both under **Warm sandbox** on an agent's settings page.

## Which run takes a warm sandbox

A run takes a warm sandbox when all of these hold:

- it belongs to the same agent, in the same thread;
- the agent's settings are at the same revision;
- it has the same harness, model and profile, and the same own `tools` and `skills`;
- the sandbox is idle and has time left.

Otherwise the run starts in a fresh sandbox. A message that arrives while the conversation's sandbox is busy starts a fresh one, and when both are idle later, the newer one is kept. If a sandbox can't take the run, for example because its host has gone, it is ended and the run starts fresh. A warm sandbox never makes a run fail.

A run that took a warm sandbox says so in `warm_from`, which holds the id of the run before it. Its events, output and cost are its own.

## How outside content carries over

A file in the sandbox may hold something an earlier run read from outside. When any earlier run in a sandbox read outside content, the next run there is treated as having read some from its start. It sends nothing without a person's [approval](approvals.md), and what it writes to memory is marked untrusted.

## What ends a warm sandbox

| Reason | When |
|---|---|
| `quiet` | its `warm` minutes pass with no run |
| `life` | 60 minutes after its first run, so a busy conversation moves to a fresh sandbox now and then |
| `settings` | the agent's settings change, or the agent is retired |
| `kill` | the kill switch is set |
| `room` | a run needs its place on a sandbox host, or the machine is short of memory |
| `limit` | the project would hold more than `max_warm`, or a newer sandbox of the same thread is kept |
| `person` | a person or an application ends it |
| `refused` | it couldn't take a run |
| `failed` | the run in it didn't complete |

Each of these appears in the [audit trail](audit-log.md) as `sandbox.kept`, `sandbox.reused` or `sandbox.ended`, the last with its reason.

## Set the project's limit

A project holds at most 4 warm sandboxes at once. You can set another limit with `max_warm`, where 0 means none, and a lower limit ends the oldest sandboxes over it. Changing it needs the scope `runs:stop`. It is also the section `warm` of the project's [settings document](settings.md).

```ts
await orThrow(fella.PUT("/v1/warm-sandboxes/settings", { body: { max_warm: 10 } }));
```

```python
fella.set_warm_settings(max_warm=10)
```

## See and end warm sandboxes

```ts
const { warm_sandboxes } = await orThrow(fella.GET("/v1/warm-sandboxes"));
for (const w of warm_sandboxes) {
  console.log(w.thread, w.last_run_id, w.ends_at);
}
await orThrow(
  fella.DELETE("/v1/warm-sandboxes/{id}", { params: { path: { id: warm_sandboxes[0].id } } }),
);
```

```python
for w in fella.list_warm_sandboxes()["warm_sandboxes"]:
    print(w["thread"], w["last_run_id"], w["ends_at"])
fella.end_warm_sandbox(warm_id)
```

A sandbox that a run is currently using can't be ended. To end it, stop the run.

In the console, the Runs page lists the warm sandboxes with the time each one ends, and it shows an End button to people who may stop runs. A run's page says when it took a warm sandbox and links to the run before it.

## What it needs

Warm sandboxes need agent-workspace with warm sessions (its RFC 0032) on each sandbox host. Talk sessions have no sandbox, so they keep none.

## Next steps

- Keep a conversation going with a `thread:` [label](memory.md#keep-a-conversation-going), which is how runs find their warm sandbox.
- Hand pieces of a task to [subagents](subagents.md), and let the lead agent carry on in its warm sandbox with `warm_for: ["trees"]`.
