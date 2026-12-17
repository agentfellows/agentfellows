# Warm sandboxes

Each run starts in a sandbox. With a warm sandbox, the sandbox a run used is kept for a few minutes after it ends, and the next run of the same conversation starts there. That run skips the sandbox's start, and it finds the files the run before it left: a file written, a repository cloned, a package installed.

The harness starts again for each run, with the prompt the server builds for that run, the conversation included. Each run keeps its own tokens, tools, budget, time limit, page and audit trail.

The examples use the [SDK](sdk.md)'s client, `fella`, and an agent's id, `agentId`.

## Turn it on

The setting `warm` is the minutes of quiet a sandbox is kept after a run, from 0 to 30. It is 5 when absent; 0 keeps none.

`warm_for` says which runs share a sandbox:

| `warm_for` | The next run that takes the sandbox |
|---|---|
| `conversations` | the next run of the same [conversation](memory.md#conversations): the same agent and the same `thread:` label. The default |
| `trees` | the agent's next run on the same lane, woken with a [subagent](subagents.md)'s answer: a lead goes on where its last run left off |

Give both to keep sandboxes for both. Any other run starts in a sandbox of its own and leaves none, so unrelated tasks never share files.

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

The console sets both under **Warm sandbox** on an agent's settings page.

## Which run takes it

A run takes a warm sandbox when all of these hold:

- it is of the same agent, in the same thread;
- the agent's settings are the same revision;
- it has the same harness, model and profile, and the same own `tools` and `skills`;
- the sandbox is idle, with time left.

Otherwise it starts in a fresh sandbox. A message that comes while the conversation's sandbox is busy starts a fresh one; when both are idle, the newer is kept. A sandbox that cannot take the run, such as one whose host has gone, is ended, and the run starts fresh: a warm sandbox never fails a run.

A run that took one says so in `warm_from`, the id of the run before it. Its events, output and cost are its own.

## Outside content

A file in the sandbox may hold what an earlier run read from outside. A run in a sandbox where any earlier run read outside content is treated as having read some from its start: it sends nothing without a person's [approval](approvals.md), and what it writes to memory is marked untrusted.

## What ends one

| Reason | When |
|---|---|
| `quiet` | its `warm` minutes pass with no run |
| `life` | 60 minutes after its first run, so a busy conversation moves to a fresh sandbox now and then |
| `settings` | the agent's settings change, or the agent is retired |
| `kill` | the kill switch is set |
| `room` | a run needs its place on a sandbox host, or the machine is short of memory |
| `limit` | the project would hold more than `max_warm`, or a newer sandbox of the same thread is kept |
| `person` | a person or an application ends it |
| `refused` | it could not take a run |
| `failed` | the run in it did not complete |

Each is in the [audit trail](audit-log.md): `sandbox.kept`, `sandbox.reused` and `sandbox.ended` with its reason.

## The project's limit

A project holds at most 4 warm sandboxes at once. Set another limit with `max_warm`, 0 for none; a lower one ends the oldest over it. It needs the scope `runs:stop`, and is also the section `warm` of the project's [settings document](settings.md).

```ts
await orThrow(fella.PUT("/v1/warm-sandboxes/settings", { body: { max_warm: 10 } }));
```

```python
fella.set_warm_settings(max_warm=10)
```

## See and end them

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

A sandbox a run is going in cannot be ended: stop the run.

In the console, the Runs page lists the warm sandboxes with when each ends, and an End button for a person who may stop runs. A run's page says when it took one, and links the run before.

## What it needs

agent-workspace with warm sessions (its RFC 0032) on each sandbox host. Talk sessions, which have no sandbox, keep none.
