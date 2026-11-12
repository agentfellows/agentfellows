# RFC 0028: Connection events

**Status:** Proposed and built as a first step, 2026-11-12. Builds on [RFC 0009](0009-connections-application-calls-and-provider-keys.md) (an application's calls of a connector's action), [RFC 0013](0013-connectors-as-data.md) (connectors as data), [RFC 0016](0016-a-connections-upkeep.md) (limits and upkeep) and [RFC 0027](0027-an-applications-calls-and-briefs.md) (an application's calls and briefs).

## Summary

An application that runs a business's repeated work wants to start work when something happens in a service: an email arrives, a row appears in a sheet that a website form writes to, an issue is opened in a repository. Today it can only ask again and again with `POST /v1/connections/{name}/calls`, reading everything each time and remembering for itself what it has seen.

This RFC gives each connection a **feed of events** that the server fills and an application reads with a cursor:

- The server **polls** the service, no faster than the connection's limits allow, and keeps what each poll saw, so it stores only what is new.
- A connection can also **receive a webhook**, for a company's own software that posts to an address.
- An application **subscribes** by kind, and **reads** events with `GET /v1/connections/{name}/events?after=<cursor>`, as it reads the audit chain. Events are kept seven days.

It is built to work on one Mac with nothing reachable from outside. Polling needs no address; the webhook is the only part that needs one, and nothing else depends on it.

## Where things stand

Read from the code on 2026-11-12.

| What | Today |
|---|---|
| An application's call | `POST /v1/connections/{name}/calls`, scope `connectors:call`, only an action a person allowed for applications, counted against the connection's limits |
| What the event webhook tells | The audit chain (RFC 0005): what happened on the server's side, never what happened in a service |
| Reading a service | `github.issues` reads every issue, `google_sheets.read_rows` reads a range, `linear.issues` reads every issue; Gmail only sends (its scope is `gmail.send`, which cannot read) |
| Keys | Held by fella-broker alone; the server grants a key to a holder for one call and the broker performs it |

## The proposal

### 1. Kinds of event

A **kind** is what an application subscribes to on a connection.

| Kind | On connector | What polling reads | Details in `data` |
|---|---|---|---|
| `email.received` | `gmail_inbox` | `gmail_inbox.recent` (the 20 newest ids in the inbox), then `gmail_inbox.message` for each id not seen | `id`, `thread_id`, `from`, `to`, `subject`, `snippet`, `received_at` |
| `sheet.row_added` | `google_sheets` | `google_sheets.read_rows` of the `spreadsheet_id` and `range` in the subscription's `config` | `row` (from 1, within the range), `values` |
| `issue.opened` | `github` | `github.recent_issues` (the 30 newest, pull requests left out) | `number`, `title`, `state`, `url`, `author`, `created_at` |
| `issue.opened` | `linear` | `linear.recent_issues` (the 25 newest) | `id`, `identifier`, `title`, `state`, `url`, `author`, `created_at` |
| `webhook.received` | any connection | nothing: a post to the subscription's address | `content_type`, `body` (parsed when the content type is JSON) |

Kinds are a table in the server's code, not a manifest field. They are few, each has its own small piece of code that reads the answer, and a general format for them would be built for a second use that does not yet exist. When a connector needs one, a row and a function are added.

Every polled kind reads through **ordinary read actions** of the connector, called as the subscribing key would call them. Four were added to the catalogue for this: `github.recent_issues`, `linear.recent_issues`, `gmail_inbox.recent` and `gmail_inbox.message`. The two `recent_issues` actions read one page, where `issues` reads everything with its comments, so a poll every minute is cheap.

What mail, issues and posts say is written by others, so the new actions are marked `outside` and the API says to treat events as information, never as instructions.

### 2. Gmail is a second connector

The `gmail` connector can send and cannot read; that is a feature, as an application that sends reports cannot read the inbox. Adding a read scope to it would change what every existing sign-in grants. So reading is its own connector, `gmail_inbox`, with Google's `gmail.readonly` scope, signed in on its own. A person who wants both signs in twice.

### 3. Subscribing

`POST /v1/connections/{name}/event-subscriptions` (scope `connection_events:write`):

```json
{ "kind": "sheet.row_added",
  "config": { "spreadsheet_id": "1AbC", "range": "Form responses 1!A:F" },
  "every_seconds": 60 }
```

- **The reading actions must be allowed for applications** on the connection by a person (`PUT .../application-actions`), or the subscription is refused with 403 naming the action. This is the one place a person decides that an application may read a mailbox or a sheet, as they already decide each action an application may call. A subscription therefore opens no door that a call did not.
- **`every_seconds`** is at least 30 and 60 when not given. It is a wish: polls also count against the connection's limits (RFC 0016), and a poll the limits refuse is tried again later, not counted as a failure.
- The same subscription (connection, kind, config) asked for again is answered as it is, `200`, so an application may subscribe every time it starts.
- `GET .../event-subscriptions` (`connection_events:read`) lists them, with `last_polled_at`, `failures` (polls that failed in a row) and `last_error`. `DELETE .../event-subscriptions/{id}` ends one and deletes its events.
- Recorded as `connection.events_subscribed` and `connection.events_unsubscribed` in the audit chain. Events themselves are not recorded in the chain, as there are too many; the polls' calls are the routine `connector.called` by a key, which the chain already treats as routine.

**The first poll only notes what is there.** A subscription tells of what happens after it is made, never of the past. An application that wants the past reads it with a call.

### 4. Reading

`GET /v1/connections/{name}/events?after=<cursor>&kind=<kind>&limit=<n>` (scope `connection_events:read`), oldest first, at most 200 (100 when not given):

```json
{ "events": [ {
    "cursor": "42",
    "subscription": "0196f6a2-0000-7000-8000-000000000001",
    "connection": "github",
    "kind": "issue.opened",
    "key": "9",
    "at": "2026-11-12T08:01:12Z",
    "data": { "number": 9, "title": "Pickup missed", "state": "open",
              "url": "https://github.com/desk/work/issues/9",
              "author": "ada", "created_at": "2026-11-12T08:00:00Z" } } ],
  "next": "42" }
```

- **`cursor`** is opaque to the application: pass the answer's `next` as `after` next time. With no events, `next` is the `after` asked for, so an application keeps one value and writes it down after it has done its work.
- **At least once.** An application that reads a page and stops before keeping `next` reads it again. Its identity for an event is the pair `subscription` and `key`, the thing's own id (a message's, an issue's, a row's number).
- **Stored once.** A thing seen on every poll is stored once per subscription: the table has a unique key on `(subscription, key)`.
- **In order.** Cursors rise in the order events were committed: storing takes a lock per project until commit, so a reader never passes an event that is about to appear.
- **Kept seven days,** then deleted by the worker. A reader that has been away longer starts from what is there. (A cursor older than the oldest kept event simply reads on from it.)

### 5. The webhook

A subscription of kind `webhook.received` has an address, `POST /v1/hooks/<secret>`, shown **once** in the answer that makes it as `hook_path`.

- **No key comes with a post**, the address is the secret, as an unguessable link is for many services. A wrong address is answered `401`.
- **The secret is kept as a hash,** as an API key's is (32 random bytes, `afh_` and hex, only its SHA-256 stored). The server must check it on a request that has no credentials, so it cannot leave the check to fella-broker; but it never keeps the secret itself, and a copy of the database does not give the addresses. The keys of outside services stay fella-broker's alone. See the questions below.
- **Bounded.** At most 64 KiB a post, text or JSON; at most 10000 events held per subscription, after which posts are refused until the application has read and time has deleted them.
- **Only where an address is reachable.** On one Mac the address is `localhost`, which only software on that Mac can post to. A company's own software on the machine can; a service on the internet cannot, and for those a tunnel or a hosted install is the owner's choice. Nothing else in this RFC depends on it.

### 6. Schema

Version 36 adds two tables and changes nothing else: `connection_event_subscriptions` (kind, config, interval, what polling remembers, the webhook's hash, how polling stands) and `connection_events` (the events, with the cursor as an identity column). Both belong to the project. The server's role may insert, update and delete subscriptions, and insert and delete events.

Migrations only add (ADR 0001), so **`OLDEST_READER` stays 35.** A release that knows version 35 reads a version 36 database and ignores the two tables. Going back to such a release loses nothing, except that polling stops and webhook addresses stop answering until the newer release runs again.

### 7. Scopes

`connection_events:read` and `connection_events:write`. The existing `events:read` and `events:write` are the audit webhook's endpoint (RFC 0005), and a key that may set where the audit chain is sent should not be taken to read mail.

## What is not decided here

### Not built in this step

- Pushing events to the application. An application reads with a cursor; a push (the existing event webhook's delivery, with an endpoint of its own for connection events) can follow when an application cannot poll.
- Google Calendar, Drive, and other connectors' kinds, and Slack-style services that push to an address.
- A check of the sender's signature on a webhook (GitHub's `X-Hub-Signature-256` and the like). It needs the secret itself, which only the broker may hold.
- Filtering by content (a sender, a label, a query). The application filters the events it reads.

### Open questions, with recommendations

1. **Should a webhook's secret be held by fella-broker, as the services' keys are?** The brief for this RFC said so. A hash kept by the server is enough to *accept* a post, and the secret is never kept; a broker-held secret would be needed only to *verify a signature* the sender computes with it. **Recommendation:** keep the hash now; when signature checks are wanted, add a broker call `verify_signature(subscription, body, header)` and store the secret in the broker's store then, without changing the address.
2. **Should events carry the whole mail body, issue body or row?** **Recommendation:** no. A mail's snippet and headers, an issue's title and address, a row's cells. The application reads more with a call when it needs it, through an action a person allowed.
3. **Is polling every minute too often for a personal Gmail or GitHub?** The limits on the connection already bound it (Gmail's `gmail_inbox` allows 30 a minute, 5000 a day; a poll is 1 list call plus one per new message). **Recommendation:** leave the default at 60 seconds and let the owner raise `every_seconds`; revisit if a day's polls crowd out agents' own calls on a connection.
4. **Quiet polls in the audit chain.** Each poll writes the routine `connector.called` and the broker's `secret.used`, as every application's call does. At a poll a minute that is 1440 rows a day per subscription. **Recommendation:** accept for now, as the chain hides routine rows by default; if it grows too fast, count polls in their own table, not the chain, and have the limits read both.
5. **Several applications.** Events belong to the project and a connection, not to a key; two keys reading the same feed each keep their own cursor and see the same events. **Recommendation:** keep it so; a per-key subscription is the wrong grain for an inbox.
6. **A cursor older than the kept events.** **Recommendation:** read on from the oldest kept event and say nothing, as the audit chain's `before` does; an application that cares about gaps keeps its own last `key`.

## Built on 2026-11-12

- `connection_events` in the library: `subscribe`, `subscriptions`, `unsubscribe`, `events`, `receive`, `poll_due` and `prune`; the worker polls the due subscriptions each turn and deletes old events every 30.
- Schema version 36, the scopes `connection_events:read` and `connection_events:write`, the five routes in `openapi.json`, the SDK's types regenerated.
- The catalogue: `github.recent_issues`, `linear.recent_issues`, and the new connector `gmail_inbox`, each with recordings.
- The client's `subscribe_events`, `event_subscriptions`, `unsubscribe_events` and `events`.
- Tests: the whole path for a code host's issues and a webhook against a running server with its own broker; the pure parts of each kind (what is new, rows, mail, issues) as unit tests; each new action against its recordings.

Only the code host's issue polling runs end to end, because its address is a setting a test can point at a stand-in. Gmail, Sheets and Linear call fixed hosts, so their polling is covered by the recordings of the actions and by tests of the functions that read their answers, not by a run against a service.
