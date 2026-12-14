# RFC 0065: Common names in the API

**Status:** Accepted, 2026-12-14; built, and released in 0.2.0.

## In one paragraph

`/v1` names some things with words of its own: `places` for a concurrency limit, proposals for approval requests, notices for notifications, and run outcomes such as `breaker`, `lost` and `time`. Each has to be learned before a first call, and the SDKs repeat them. This RFC renames those, once, before the repository is public, to the words developers know: `max_concurrent`, approvals, notifications, and outcomes such as `failed` and `timed_out`. Every setting takes the `FELLA_` prefix. The old names stop working in 0.2.0, in one break, while only the project's own applications use `/v1`. The API reference's groups take their pages' titles. Other words of the API, such as wake, shift, lane and member, stay as they are and are defined in a glossary.

## Words used here

- **Rename:** a path, operation, field, enum value or setting given a new name, with the same behaviour.
- **Break:** a release after which the old name no longer works.

## Why

1. **Some of the API's words are private vocabulary.** A developer reading `"places": 3` or the outcome `breaker` cannot tell what it means without the guide.
2. **One thing has several names.** The approvals feature is `/v1/proposals`; the notifications page documents `/v1/notices`; the per-agent concurrency setting is `FELLA_AGENT_PLACES` beside `FELLA_MAX_RUNS`; Compose's settings are `AF_ORIGIN` for `FELLA_ORIGIN`.
3. **The SDKs repeat them** as method and field names: `list_proposals`, `send_notice`.
4. **Now is the cheapest time.** The SDKs are not on npm or PyPI, the repository is private, and the release is 0.1.0. After the repository is public, each rename breaks applications we do not know about.

## How others do it

- **Stripe** renames through dated API versions, keeping the old shape for accounts pinned to an old version.
- **Kubernetes** serves a deprecated API version beside the new one for several releases, warns on each call, and removes it on a published date.
- **GitHub** marks deprecated REST endpoints in its OpenAPI description and sends a `Deprecation` header before removal.
- **RFC 9745** standardises the `Deprecation` response header; RFC 8594 the `Sunset` header for the removal date.

Each serves old and new names side by side for a period, because outside applications depend on the old ones. No outside application depends on `/v1` yet.

## The design

### 1. Renames

| Now | After | Why |
|---|---|---|
| `places` on `PUT /v1/limits/{key}` | `max_concurrent` | A limit on runs at once. |
| `FELLA_AGENT_PLACES` | `FELLA_AGENT_MAX_RUNS` | Pairs with `FELLA_MAX_RUNS`. |
| `/v1/proposals`, `/v1/proposals/{id}`, `/v1/proposals/{id}/decide` and its passkey steps; the `Proposal` record | `/v1/approvals`, `/v1/approvals/{id}`, `/v1/approvals/{id}/decide` and its passkey steps; `Approval` (`listApprovals`, `getApproval`, `decideApproval`) | The feature, its tag, its guide page and the console page are already called Approvals. |
| `/v1/notices` and its routes; `sendNotice`, `listNotices`, `acknowledgeNotices`, `markNoticeSeen`, `getNoticeSettings`, `setNoticeSettings`, `noticeFeed` | `/v1/notifications` and its routes; `sendNotification`, `listNotifications`, `acknowledgeNotifications`, `markNotificationSeen`, `getNotificationSettings`, `setNotificationSettings`, `notificationFeed` | The guide page is Notifications. |
| Run outcomes `error`, `stopped`, `refused`, `breaker`, `budget`, `lost`, `time` | `failed`, `cancelled`, `blocked`, `guardrail`, `budget_exceeded`, `interrupted`, `timed_out`; `done` stays | The words of job queues and CI systems. `blocked` is a run the pre-flight checks kept from starting; `guardrail` one a guardrail rule stopped; `interrupted` one whose sandbox session was lost. |
| Tags `wakes`, `at-once`, `together`, `telling`, `access`, and the API reference pages named after them (`api/wakes` and the rest) | `durable-runs`, `concurrent-runs`, `rooms-and-briefs`, `notifications`, `access-control` | A tag names a group of operations in the OpenAPI description and the address of its reference page; these match the pages' titles. No operation changes. |
| Compose's `AF_LISTEN`, `AF_ORIGIN`, `AF_PROJECT`, `AF_SERVICES`, `AF_TOOLS_URL`, `AF_UID`, `AF_PG_PORT`, `AF_REGISTRY` | `FELLA_` with the same rest | One prefix for every setting. |

### 2. Kept, and defined in a glossary

The guide gains a glossary page that defines each word the API keeps in one line, and the API reference links to it.

| Word | Meaning |
|---|---|
| wake | A request to start an agent's work, from an event, a schedule, a timer or a signal; the same key twice starts it once. |
| shift | The run that handles one or more wakes merged on a lane. |
| lane | Runs on one lane run one at a time; an agent's lanes run side by side. |
| member | A person or an agent in the project's organisation. An agent is added with `POST /v1/members` and `kind: "agent"`. |
| revision | One saved version of an agent's settings; `PUT /v1/agents/{id}/settings` (`reviseAgent`) makes the next. |
| hold | A stop on the project: `stop_all` (the kill switch), `draining` or `paused`. |
| grade | What an agent's settings may use, such as the highest model tier and the most it may spend. |
| tier | A numbered model slot, 0 to 5, that the project maps to a model. A run's `model` and `profile_id` take its place. |
| signal, schedule, timer | As in workflow engines. |

### 3. One break in 0.2.0

- **The old paths, the `places` field, the old outcome values and the old settings** stop working in 0.2.0. A call to `/v1/proposals` or `/v1/notices` answers 404; `places` is refused with 400 as an unknown field; the server refuses to start when `FELLA_AGENT_PLACES` is set, and names `FELLA_AGENT_MAX_RUNS`. Compose's files and `deploy/init.sh` read only the `FELLA_` names, and `init.sh` names any `AF_` setting it finds in `.env` with its new name.
- **The changelog of 0.2.0** lists every rename, old and new, so an application's author changes them in one pass.
- **The SDKs and the Rust client** are generated or updated to the new names in the same release.

### 4. What is recorded

New audit records use new kinds, such as `approval.decided` and `notification.sent`. Records already in a project's audit chain keep the kinds they were written with, so the chain verifies as before. The guide's audit page lists both.

### 5. Prose in the same release

The same release rewrites the operation summaries that read as prose ("The agents' door to their tools", "A text file's words", "Take an agent's memory out") into plain ones, removes the internal RFC numbers from the public descriptions, and uses response and error in place of answer and refusal. These change no behaviour and need no alias.

## Not in this RFC

- **Library and table names inside the server,** such as the `agent-shift` crate and database tables. They are not part of `/v1`.
- **A versioned API** with dated or numbered versions. `/v1` stays; this is one rename before the API is public.

## What does not change

- Every operation's behaviour, scope and limits.
- `/v1` as the API's prefix.
- Audit records already written.

## Steps

1. **The server:** new paths, operation ids, fields, enum values and settings, and runs already ended given their new outcome by a migration. Exit: every route's tests pass under its new name; a call to an old path answers 404; a server with `FELLA_AGENT_PLACES` set refuses to start and names `FELLA_AGENT_MAX_RUNS`.
2. **The SDKs and the Rust client,** regenerated and updated. Exit: `pnpm generate` and `uv run scripts/generate.py` produce the new names, and each SDK's tests pass against the server.
3. **The console, `fella init` and Compose files.** Exit: the console, a system made by `fella init` and the Compose test run on the new names.
4. **The guide, the glossary, the README, the examples and the landing page.** Exit: no old name outside the changelog and the compatibility note.

## Exit criteria

- A developer finds `list_approvals` and `send_notification` in either SDK, and reads a run's outcome, without the guide.
- An application written for 0.1.0 is moved to 0.2.0 with the changelog's list alone.

## Decided

1. **One break in 0.2.0,** with no aliases: only the project's own applications use `/v1` today, and aliases would be code to write and remove.
2. **`done` stays** as the outcome of a run that finished well.
3. **Wake, shift, lane, member and `reviseAgent` stay** as they are, defined in the glossary.
4. **The tags take their pages' titles,** and the reference pages' addresses with them.
5. **Scopes follow the paths:** `notices:read` and `notices:write` become `notifications:read` and `notifications:write`, and a migration renames them on the keys that hold them, so those keys keep working.
6. **The new names go everywhere in `/v1`,** beyond paths and records: fields such as `proposal_id` become `approval_id`, the AG-UI `CUSTOM` event `proposal` becomes `approval`, and new audit records take `approval.*` and `notification.*` kinds.
7. **Built one rename at a time:** each pull request changes the server, the Rust client, both SDKs, the console and the guide together, so `main` works after each. In order: `max_concurrent` and `FELLA_AGENT_MAX_RUNS`; the run outcomes; approvals; notifications; the tags; Compose's `FELLA_` settings.
