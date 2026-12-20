# Keep an audit trail

The audit trail records every change in a project: who made it, what it was and when. Each event is chained to the one before it by a hash, so any later edit to the history can be detected. You can read and search it, check that it is whole, add events of your own, and have it sent to your application as it grows.

## Before you start

You'll need the [SDK](sdk.md)'s client, `fella`, with a key that has the scope `audit:read`. Adding events needs `audit:write`.

## Read and search the trail

This lists the last week's events about runs:

```ts
const { events } = await orThrow(
  fella.GET("/v1/audit", { params: { query: { area: "run", days: 7, limit: 20 } } }),
);
for (const event of events) console.log(event.occurred_at, event.action, event.actor.kind);
```

```python
events = fella.list_audit(area="run", days=7, limit=20)["events"]
for event in events:
    print(event["occurred_at"], event["action"], event["actor"]["kind"])
```

Each event has an `action`, such as `run.requested`, an `actor` that did it, such as a key or a person, a target, its `data`, and its place in the chain, `seq` and `hash`. You can narrow the list with these:

| Parameter | Keeps |
|---|---|
| `area` | Actions in one area, the part before the dot, such as `agent` |
| `actor` | Events by one kind of actor, such as `key` or `person` |
| `days` | Events from the last this many days |
| `q` | Events with all of these words, up to 10, in the action, actor, target or data |

## Check that the trail is whole

```ts
const result = await orThrow(fella.GET("/v1/audit/verify"));
```

```python
result = fella.verify_audit()
```

The server computes the chain again from its first event. The answer's `ok` says whether every event matches, and when one doesn't, `broken_at` names the first event that was changed.

## Record your own events

Your application can add its own events to the same trail, such as a person editing a page in your app:

```ts
await orThrow(
  fella.POST("/v1/audit/events", {
    body: {
      events: [
        {
          actor: { kind: "person", id: "editor" },
          action: "page.edited",
          target_kind: "page",
          target_id: "release-notes",
        },
      ],
    },
  }),
);
```

```python
fella.record_audit_events(
    events=[
        {
            "actor": {"kind": "person", "id": "editor"},
            "action": "page.edited",
            "target_kind": "page",
            "target_id": "release-notes",
        }
    ]
)
```

The events are added in order, all or none. In the chain, the actor is the key that sent them, and the actor your application names is kept in the event's data as `by`. That way the trail never claims a person did something that only your application says they did.

## Send events to your application

The server can deliver the trail to an address of yours as it grows, for example to keep a copy in your own storage:

1. Make a webhook secret with `POST /v1/webhook-secret`, and keep it. It is shown only once.
2. Set the address with `PUT /v1/event-endpoint`:

   ```ts
   await orThrow(
     fella.PUT("/v1/event-endpoint", {
       body: { url: "https://example.com/audit", actions: ["run.", "approval."], start: "now" },
     }),
   );
   ```

   ```python
   fella.set_event_endpoint(
       url="https://example.com/audit", actions=["run.", "approval."], start="now"
   )
   ```

   `actions` is optional and keeps only the actions that start with one of its entries. `start` chooses where delivery begins: `now` for the next event, or `beginning` for the first one ever.

3. Check each delivery's signature with the SDK's [`verifyWebhook`](sdk.md#check-a-webhook).

Events arrive in batches, oldest first. A batch your address doesn't accept is sent again, after 2, 4 and 8 seconds and so on, up to an hour apart. So an event may arrive twice, but never out of order, and keeping the highest `seq` you have taken is enough to skip repeats.

## Next steps

- See who decided each command and approval in [Command rules](command-rules.md) and [Approvals](approvals.md).
- Browse the trail in the [console](console.md).

Reference: [Audit trail API](api/audit.md).
