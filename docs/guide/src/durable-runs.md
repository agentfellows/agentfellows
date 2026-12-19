# Durable runs

An agent can start work because something happened: an event in your application, a set time, a schedule or a signal. The server keeps each of these in its database, so they survive restarts.

The examples use the [SDK](sdk.md)'s client, `fella`, and an agent's id, `agentId`.

## Waking an agent

```ts
await orThrow(
  fella.POST("/v1/wakes", {
    body: {
      agent_id: agentId,
      task: "Announce version 2.4.",
      key: "release:2.4:published",
    },
  }),
);
```

```python
fella.wake_agent(
    agent_id=agent_id,
    task="Announce version 2.4.",
    key="release:2.4:published",
)
```

`key` names the event. A second wake with the same key does nothing, so it is safe to send an event again.

Wakes that arrive within five seconds of each other merge into one run that carries every task.

## Running on a schedule

```ts
await orThrow(
  fella.PUT("/v1/schedules/{key}", {
    params: { path: { key: "morning-digest" } },
    body: {
      agent_id: agentId,
      cron: "0 8 * * 1-5",
      time_zone: "Europe/London",
      task: "Write the morning digest.",
    },
  }),
);
```

```python
fella.put_schedule(
    "morning-digest",
    agent_id=agent_id,
    cron="0 8 * * 1-5",
    time_zone="Europe/London",
    task="Write the morning digest.",
)
```

If the server was down at a scheduled time, the run happens when it comes back.

## Running once, at a set time

```ts
await orThrow(
  fella.PUT("/v1/timers/{key}", {
    params: { path: { key: "reminder:2.4" } },
    body: {
      agent_id: agentId,
      at: new Date(Date.now() + 3_600_000).toISOString(),
      task: "Remind the team to share the notes.",
    },
  }),
);
```

```python
from datetime import UTC, datetime, timedelta

fella.put_timer(
    "reminder:2.4",
    agent_id=agent_id,
    at=(datetime.now(UTC) + timedelta(hours=1)).isoformat(),
    task="Remind the team to share the notes.",
)
```

Setting the same key again moves the timer to the new time.

## Waiting for a signal

An agent can wait for something outside, such as a deploy:

```ts
await orThrow(
  fella.PUT("/v1/waits/{key}", {
    params: { path: { key: "deploy:2.4" } },
    body: {
      agent_id: agentId,
      task: "Write the changelog entry.",
      timeout_seconds: 86_400,
    },
  }),
);
```

```python
fella.put_wait(
    "deploy:2.4",
    agent_id=agent_id,
    task="Write the changelog entry.",
    timeout_seconds=86_400,
)
```

When the deploy ends, it sends the signal:

```ts
await orThrow(
  fella.POST("/v1/signals/{key}", {
    params: { path: { key: "deploy:2.4" } },
    body: { data: { version: "2.4", environment: "production" } },
  }),
);
```

```python
fella.send_signal("deploy:2.4", data={"version": "2.4", "environment": "production"})
```

The agent then runs with the task and the signal's data. A signal sent before the wait is kept for it. For the outside system, a key with only the scope `signals:send` is all it needs.

## Events from services

A connection can report new emails, issues, spreadsheet rows and webhooks. You subscribe with `POST /v1/connections/{name}/event-subscriptions`, read the events, and wake an agent for the ones that matter.

## Limiting woken work

```ts
await orThrow(
  fella.PUT("/v1/wake-settings", {
    body: { time_zone: "Europe/London", from: "08:00", to: "18:00", daily_cap_usd: 10 },
  }),
);
```

```python
fella.set_wake_settings(
    time_zone="Europe/London", from_="08:00", to="18:00", daily_cap_usd=10
)
```

Outside these hours, or once the cap is reached, the work waits for the next opening.

## Example

[`examples/durable-runs`](https://github.com/agentfellows/agentfellows/tree/main/examples/durable-runs) uses all of these, in TypeScript, Rust and curl.

Reference: [Durable runs API](api/durable-runs.md).
