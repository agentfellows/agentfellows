# Audit trail

The audit log records every change in a project: who made it, what it was and when. Each event is chained to the one before it.

The examples use the [SDK](sdk.md)'s client, `fella`.

## Read and search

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

`q` searches the events' words.

## Verify the chain

```ts
const result = await orThrow(fella.GET("/v1/audit/verify"));
```

```python
result = fella.verify_audit()
```

The server computes the chain again from its first event and reports any event that was changed.

## Record your own events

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

## Send events to your application

`PUT /v1/event-endpoint` sets an address that receives the events, in order and signed. It needs a webhook secret, from `POST /v1/webhook-secret`. Check each delivery with the SDK's [`verifyWebhook`](sdk.md#check-a-webhook).

Reference: [Audit trail API](api/audit.md).
