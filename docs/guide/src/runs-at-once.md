# Run work side by side

An agent can work on several things at once. Lanes keep related runs in order, limits cap how many run together, and a hold stops everything when you need it to.

## Before you start

You'll need an agent, as [Create and run agents](agents.md) shows, and the [SDK](sdk.md)'s client, `fella`. The examples use the agent's id, `agentId`.

## Keep related runs in order with lanes

Runs on the same lane run one at a time, and runs on different lanes run side by side. A chat with one customer, for example, can use one lane, so its answers come in order.

```ts
await orThrow(
  fella.POST("/v1/runs", {
    body: { agent_id: agentId, task: "Answer the customer.", lane: "chat:42", priority: 2 },
  }),
);
```

```python
fella.request_run(
    agent_id=agent_id, task="Answer the customer.", lane="chat:42", priority=2
)
```

A run without a lane gets a lane of its own. When the limits are full, the run with the highest `priority` starts first.

## Limit how many run at once

A limit caps the runs under one key at `max_concurrent` at once.

```ts
await orThrow(
  fella.PUT("/v1/limits/{key}", {
    params: { path: { key: `agent:${agentId}` } },
    body: { max_concurrent: 3 },
  }),
);
const { limits } = await orThrow(fella.GET("/v1/limits"));
```

```python
fella.set_limit(f"agent:{agent_id}", max_concurrent=3)
limits = fella.list_limits()["limits"]
```

| Key | Limits |
|---|---|
| `agent:ID` | One agent |
| `profile:ID` | One provider profile. Set it to 1 for a local model that takes one request at a time |

`FELLA_MAX_RUNS` limits the whole server, to 16 runs by default, and `FELLA_AGENT_MAX_RUNS` limits every agent that has no limit of its own. The server also holds back new runs when the machine is short of memory.

A queued run says why it is waiting in `waiting_for`, such as `agent:ID 3 of 3`.

## Stop everything at once

A hold of the kind `stop_all` stops every run and turns away new ones until you clear it. Everyone in the project gets an urgent notification when the hold is set and when it is cleared. To clear it with a person's session, the person signs in again if their last sign-in was more than 10 minutes ago; a key clears it as before. The console sets it with **Stop every agent** ([Console](console.md)).

```ts
const hold = await orThrow(
  fella.POST("/v1/holds", { body: { kind: "stop_all", reason: "Checking a problem" } }),
);
await orThrow(fella.DELETE("/v1/holds/{id}", { params: { path: { id: hold.id } } }));
```

```python
hold = fella.set_hold(kind="stop_all", reason="Checking a problem")
fella.clear_hold(hold["id"])
```

A hold of the kind `paused` pauses one group's agents.

## Next steps

- Hand pieces of a task to [subagents](subagents.md), which run side by side.
- Start runs from events and schedules with [durable runs](durable-runs.md).

Reference: [Concurrent runs API](api/concurrent-runs.md).
