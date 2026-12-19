# Notifications

Notifications tell people what needs their attention. Escalations bring stuck work to someone who can move it forward.

The examples use two clients of the [SDK](sdk.md): `fella`, with your application's key, and `person`, with a signed-in person's session.

## Sending a notification

```ts
await orThrow(
  fella.POST("/v1/notifications", {
    body: {
      kind: "release.ready",
      severity: "action",
      title: "The notes for 2.4 are ready to read",
      key: "release:2.4",
    },
  }),
);
```

```python
fella.send_notification(
    kind="release.ready",
    severity="action",
    title="The notes for 2.4 are ready to read",
    key="release:2.4",
)
```

| Severity | When it is sent |
|---|---|
| `urgent` | At once |
| `action` | At once, or when the person's quiet hours end |
| `info` | In the daily digest |

When the work is done, you can clear its notifications with the same `key`:

```ts
await orThrow(fella.POST("/v1/notifications/acknowledge", { body: { key: "release:2.4" } }));
```

```python
fella.acknowledge_notifications(key="release:2.4")
```

## Showing them to people

```ts
const { notifications } = await orThrow(person.GET("/v1/notifications"));
```

```python
notifications = person.list_notifications()["notifications"]
```

`GET /v1/notifications/feed` waits for new ones. Each person can set their time zone and quiet hours with `PUT /v1/notifications/settings`.

## Changes to access

When a change could let someone in, the server tells every admin at once, whoever made the change: in the console, through the API with a key, or on the server's machine. The admin who made a change isn't told about their own change. Each notification links to its event in the audit log, `/audit?at=SEQ`.

| What happened | Severity |
|---|---|
| `fella-server invite` or `fella-server sign-in-link` run on the server's machine | `urgent` |
| A sign-in link made in the console or the API | `action` |
| A person's access changed, or a person removed | `action` |
| A key made that can make keys or change people (`keys:write`, `people:write` or every scope) | `action` |
| A key expiring within 14 days | `action` |
| The same key expiring within a day | `urgent` |

The server checks every hour for keys that are about to expire, and sends one notification for each key at 14 days and another at 1 day. These notifications link to the API keys page.

## Escalations

The server raises an escalation when:

- an agent's runs end in error twice in a row
- a rule stops a run
- an approval waits for more than 24 hours

Your application can raise its own escalations too:

```ts
const raised = await orThrow(
  fella.POST("/v1/escalations", {
    body: {
      kind: "blocked",
      subject_id: "release:2.4",
      title: "The release is blocked",
      reason: "The test results are missing.",
    },
  }),
);
```

```python
raised = fella.raise_escalation(
    kind="blocked",
    subject_id="release:2.4",
    title="The release is blocked",
    reason="The test results are missing.",
)
```

An escalation goes first to the group's lead. After 24 hours, it goes to the project's people. You can change these steps with `PUT /v1/escalation-policies`, or on the console's Escalations page. When your application gives no link of its own, the person who is told about an escalation gets a link to its page in the console.

Reference: [Notifications API](api/notifications.md).
