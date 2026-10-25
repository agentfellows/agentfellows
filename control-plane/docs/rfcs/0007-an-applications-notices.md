# RFC 0007: An application's notices

**Status:** Accepted, 2026-10-25, by the maintainer; built on 2026-10-25.

## Summary

The server already tells a project's people of its own escalations, through agent-herald, on each person's feed (RFC 0004, Delivery). An application built on the server has notices of its own to tell the same people: a budget nearly spent, a backup that failed, a part of it that restarted, a review waiting. This RFC lets the application tell them through the server, so its people have one feed, one set of quiet hours and one list of what they have not yet seen.

## Why

Without this, an application that wants to tell its owner of a failed backup must run agent-herald itself, with its own recipients and its own feed, and the owner then reads two feeds with two sets of quiet hours. The server already holds the people, their sessions and the rules. What a notice says, and when it stops being true, is the application's.

## Design

```mermaid
sequenceDiagram
    participant A as the application
    participant S as fella-server
    participant H as agent-herald
    participant P as a person
    A->>S: POST /v1/notices {kind, severity, title, key}
    S->>H: one notice for each person, in one transaction
    H->>P: on their feed: urgent now, action after quiet hours, info in the digest
    P->>S: GET /v1/notices (the list and the counts)
    P->>S: POST /v1/notices/{id}/seen
    S->>H: every notice of theirs with that key is seen
    A->>S: POST /v1/notices/acknowledge {key}
    S->>H: every notice of the project with that key is seen
```

1. **Telling.** `POST /v1/notices` (scope `notices:write`) with `kind`, `severity` (`info`, `action` or `urgent`), `title`, and optionally `body`, `link`, `key` and `people`. It tells all the project's people, or only the listed ones, each of whom must be a person of the project (otherwise the request is refused and nothing is told). One notice is written for each person, in one transaction. The kind is lowercase words with dots and underscores, 1 to 64 characters, and must not start with `escalation`, which is the server's own. Answers 201 with `{"notices": [ids]}`.
2. **Keys.** A notice's `key` is the application's own. Inside agent-herald it is kept as `app:<project id>:<key>`, so two projects never clear each other's, and the server's own keys (`escalation:<id>`) cannot be reached. agent-herald's repeat suppression applies per key as usual: the same key said again soon is recorded as suppressed and not sent.
3. **Clearing.** `POST /v1/notices/acknowledge` (scope `notices:write`) with `{"key": ...}` marks every notice of the project with that key seen, for every person, and answers `{"acknowledged": n}`.
4. **A person's list.** `GET /v1/notices?before=&limit=` is for a person's session only, as the feed is: their own notices newest first (`id`, `kind`, `severity`, `title`, `body`, `link`, `status`, `created_at`, `acknowledged_at`), 50 unless `limit` says (200 at most), with `unacknowledged` (not seen and not suppressed) and `urgent` (of those) counts. `status` is `new` (not yet routed), `routed` or `suppressed`. The feed stays the way to hear of a notice as it is sent; the list is the way to see what is unseen.
5. **Seen.** `POST /v1/notices/{id}/seen` now also marks seen every other notice of that person with the same key, so a person who has read one thing is not left with its repeats. When the notice is an escalation's, the escalation is marked seen as `POST /v1/escalations/{id}/seen` does, by the same person. The answer is unchanged.
6. **A person's own times.** `GET` and `PUT /v1/notices/settings` (a person's session only): `time_zone`, `quiet_from` and `quiet_to` (local `HH:MM`, both or neither) and `digest_at` (`HH:MM`). A person who never set any has UTC, no quiet hours and the digest at 08:00. The time zone is checked as agent-herald checks it.
7. **What is recorded.** `notice.sent` with the kind, severity and how many people, `notice.acknowledged` with the key and how many notices, and `notices.settings_set` with the settings. The title and body are never in the audit chain.

## Not in this RFC

- **A person's own rules by kind.** The rules stay the server's, global by severity. A person choosing, say, that `backup.failed` always reaches them at once needs agent-herald to keep rules per recipient, which it does not yet; it comes after that.
- **Other channels** than the feed (a push to a phone, mail). They are agent-herald's channels to add, and would need no change to this API.
- **Listing the application's keys** or reading a notice back with an API key: an application knows what it sent, and a person's list is theirs alone.
