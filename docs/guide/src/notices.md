# Notifications

Notices tell people what needs them. Escalations bring stuck work to someone who can move it.

The examples use two clients of the [SDK](sdk.md): `fella`, with your application's key, and `person`, with a signed-in person's session.

## Send a notice

```ts
await orThrow(
  fella.POST("/v1/notices", {
    body: {
      kind: "release.ready",
      severity: "action",
      title: "The notes for 2.4 are ready to read",
      key: "release:2.4",
    },
  }),
);
```

| Severity | Sent |
|---|---|
| `urgent` | At once |
| `action` | At once, or when the person's quiet hours end |
| `info` | In the daily digest |

When the work is done, clear its notices with the same `key`:

```ts
await orThrow(fella.POST("/v1/notices/acknowledge", { body: { key: "release:2.4" } }));
```

## Show them

```ts
const { notices } = await orThrow(person.GET("/v1/notices"));
```

`GET /v1/notices/feed` waits for new ones. Each person sets their time zone and quiet hours with `PUT /v1/notices/settings`.

## Escalations

The server raises an escalation when:

- an agent's runs end in error twice in a row
- a rule stops a run
- a proposal waits for more than 24 hours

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

It goes first to the group's lead. After 24 hours, it goes to the project's people. Change the steps with `PUT /v1/escalation-policies`.

Reference: [Notifications API](api/telling.md).
