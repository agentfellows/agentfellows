# Notify people and escalate stuck work

Notifications tell people what needs their attention, such as notes ready to read. Escalations bring stuck work, such as a run that keeps failing, to someone who can move it forward. The server sends some of both itself, and your application can send its own.

## Before you start

You'll need two clients of the [SDK](sdk.md): `fella`, with your application's key, and `person`, with a signed-in person's session. A person's notifications are their own, so only their session can read them.

## Send a notification

Each notification has a `kind` you choose, a severity, a title, and a `key` that groups the notifications about one piece of work:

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

## Clear notifications when the work is done

When the work is done, you can clear its notifications with the same `key`:

```ts
await orThrow(fella.POST("/v1/notifications/acknowledge", { body: { key: "release:2.4" } }));
```

```python
fella.acknowledge_notifications(key="release:2.4")
```

## Show notifications to people

```ts
const { notifications } = await orThrow(person.GET("/v1/notifications"));
```

```python
notifications = person.list_notifications()["notifications"]
```

To show new ones as they arrive, read `GET /v1/notifications/feed`:

- **Called without `after`,** it answers only with a cursor to read on from.
- **Called with `after` and `wait`,** it holds the request until a new notification arrives or the seconds pass.

Each person can set their time zone and quiet hours with `PUT /v1/notifications/settings`. A person who never set them has UTC, no quiet hours, and the digest at 08:00.

## How admins hear about changes to access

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

## Escalate stuck work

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

The answer holds the `escalation`. If one is already open for the same `kind` and subject, the server answers with that one, and `raised` is `false`, so raising the same problem twice is safe.

### Where an escalation goes

An escalation goes first to the group's lead. After 24 hours, it goes to the project's people, urgently. You can change these steps with `PUT /v1/escalation-policies`, or on the console's Escalations page. When your application gives no link of its own, the person who is told about an escalation gets a link to its page in the console.

### Answer an escalation

A person ends an escalation by answering it: what they did, or why the work can stay as it is.

```ts
await orThrow(
  person.POST("/v1/escalations/{id}/answer", {
    params: { path: { id: raised.escalation.id } },
    body: { answer: "Added the test results; the release can go ahead." },
  }),
);
```

```python
person.answer_escalation(
    raised["escalation"]["id"],
    answer="Added the test results; the release can go ahead.",
)
```

When an escalation wakes an agent, the agent answers with the server's tool `escalation_answer`.

## Next steps

- Ask a person to decide an action with [approvals](approvals.md).
- See every notification and escalation in the [audit trail](audit-log.md).

Reference: [Notifications API](api/notifications.md).
