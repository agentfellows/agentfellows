# Notifications

Notifications tell people what needs them. Escalations bring stuck work to someone who can move it.

The examples use two clients of the [SDK](sdk.md): `fella`, with your application's key, and `person`, with a signed-in person's session.

## Send a notification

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

| Severity | Sent |
|---|---|
| `urgent` | At once |
| `action` | At once, or when the person's quiet hours end |
| `info` | In the daily digest |

When the work is done, clear its notifications with the same `key`:

```ts
await orThrow(fella.POST("/v1/notifications/acknowledge", { body: { key: "release:2.4" } }));
```

```python
fella.acknowledge_notifications(key="release:2.4")
```

## Show them

```ts
const { notifications } = await orThrow(person.GET("/v1/notifications"));
```

```python
notifications = person.list_notifications()["notifications"]
```

`GET /v1/notifications/feed` waits for new ones. Each person sets their time zone and quiet hours with `PUT /v1/notifications/settings`.

## Changes to access

The server tells every admin of a change that could let someone in, at once, whoever made it: in the console, through the API with a key, or on the server's machine. The admin who made a change is not told of it. Each notification links to its event in the audit log, `/audit?at=SEQ`.

| What happened | Severity |
|---|---|
| `fella-server invite` or `fella-server sign-in-link` run on the server's machine | `urgent` |
| A sign-in link made in the console or the API | `action` |
| A person's access changed, or a person removed | `action` |
| A key made that can make keys or change people (`keys:write`, `people:write` or every scope) | `action` |
| A key expiring within 14 days | `action` |
| The same key expiring within a day | `urgent` |

The server looks for keys about to expire every hour, and tells of each once at 14 days and once at 1. Their notifications link to the API keys page.

## Escalations

The server raises an escalation when:

- an agent's runs end in error twice in a row
- a rule stops a run
- an approval waits for more than 24 hours

Your application can raise its own:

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

It goes first to the group's lead. After 24 hours, it goes to the project's people. Change the steps with `PUT /v1/escalation-policies`, or on the console's Escalations page. A person told of one without a link of the application's is linked to its page in the console.

Reference: [Notifications API](api/notifications.md).
