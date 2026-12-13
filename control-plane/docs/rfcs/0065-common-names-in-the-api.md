# RFC 0065: Common names in the API

**Status:** Proposed, 2026-12-13.

## In one paragraph

`/v1` names some things with words of its own: `places` for a concurrency limit, proposals for approval requests, notices for notifications, and run outcomes such as `breaker`, `lost` and `time`. Each has to be learned before a first call, and the SDKs repeat them. This RFC renames those, once, before the repository is public, to the words developers know: `max_concurrent`, approvals, notifications, and outcomes such as `failed` and `timed_out`. Every setting takes the `FELLA_` prefix. Old paths, request fields and settings keep working for the 0.2 releases, marked deprecated, and are removed in 0.3.0. Other words of the API, such as wake, shift, lane and member, stay as they are and are defined in a glossary.

## Words used here

- **Rename:** a path, operation, field, enum value or setting given a new name, with the same behaviour.
- **Alias:** an old path or request field the server still accepts after a rename.
- **Deprecated:** marked in the OpenAPI description (`deprecated: true`) and answered with a `Deprecation` header (RFC 9745) and a `Link` to the new name.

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

Serving old and new names side by side for a stated period, marked in the description and in each response, is common to them.

## The design

### 1. Renames

| Now | After | Why |
|---|---|---|
| `places` on `PUT /v1/limits/{key}` | `max_concurrent` | A limit on runs at once. |
| `FELLA_AGENT_PLACES` | `FELLA_AGENT_MAX_RUNS` | Pairs with `FELLA_MAX_RUNS`. |
| `/v1/proposals`, `/v1/proposals/{id}`, `/v1/proposals/{id}/decide` and its passkey steps; the `Proposal` record | `/v1/approvals`, `/v1/approvals/{id}`, `/v1/approvals/{id}/decide` and its passkey steps; `Approval` (`listApprovals`, `getApproval`, `decideApproval`) | The feature, its tag, its guide page and the console page are already called Approvals. |
| `/v1/notices` and its routes; `sendNotice`, `listNotices`, `acknowledgeNotices`, `markNoticeSeen`, `getNoticeSettings`, `setNoticeSettings`, `noticeFeed` | `/v1/notifications` and its routes; `sendNotification`, `listNotifications`, `acknowledgeNotifications`, `markNotificationSeen`, `getNotificationSettings`, `setNotificationSettings`, `notificationFeed` | The guide page is Notifications. |
| Run outcomes `done`, `error`, `stopped`, `refused`, `breaker`, `budget`, `lost`, `time` | `completed`, `failed`, `cancelled`, `blocked`, `guardrail`, `budget_exceeded`, `interrupted`, `timed_out` | The words of job queues and CI systems. `blocked` is a run the pre-flight checks kept from starting; `guardrail` one a guardrail rule stopped; `interrupted` one whose sandbox session was lost. |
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

### 3. Compatibility through 0.2

- **Old paths** are aliases of the new ones, answering the same, with `Deprecation` and `Link` headers. The OpenAPI description lists them with `deprecated: true`.
- **The old request field** `places` is accepted beside `max_concurrent`. Giving both is refused with 400.
- **Responses and enum values** use the new names only. An application that reads `outcome` or a proposal's or notice's record from a response changes when it upgrades.
- **`FELLA_AGENT_PLACES` and Compose's `AF_` settings** are read when the new name is not set, and the server logs a warning at start.
- **The SDKs** are generated from the new names only.
- **0.3.0 removes** the aliases, old fields and old settings. The changelog of 0.2.0 lists every rename with its removal release.

### 4. What is recorded

New audit records use new kinds, such as `approval.decided` and `notification.sent`. Records already in a project's audit chain keep the kinds they were written with, so the chain verifies as before. The guide's audit page lists both for the 0.2 releases.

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

1. **The server:** new paths, operation ids, fields, enum values and settings; old paths, fields and settings as aliases with `Deprecation` headers. Exit: every route's tests pass under its new name; a call to an old path answers the same with a `Deprecation` header; a request with both `places` and `max_concurrent` is refused.
2. **The SDKs and the Rust client,** regenerated and updated. Exit: `pnpm generate` and `uv run scripts/generate.py` produce the new names, and each SDK's tests pass against the server.
3. **The console, `fella init` and Compose files.** Exit: the console works against a server with the aliases turned off in its tests.
4. **The guide, the glossary, the README, the examples and the landing page.** Exit: no old name outside the changelog and the compatibility note.
5. **0.3.0:** the aliases, old fields and old settings removed.

## Exit criteria

- A developer finds `list_approvals` and `send_notification` in either SDK, and reads a run's outcome, without the guide.
- An application written for 0.1.0 keeps working on 0.2.x, apart from reading the renamed response fields and outcomes, and is told which calls are deprecated.

## Open questions

1. **Aliases or a clean break.** Nothing outside the project's own applications depends on `/v1` yet. A clean break in 0.2.0 is less code; aliases through 0.2 are kinder to applications already written. This RFC proposes aliases.
2. **`done` or `succeeded`.** This RFC proposes `completed`, the word GitHub Actions and most job queues use.
