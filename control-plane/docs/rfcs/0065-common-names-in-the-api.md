# RFC 0065: Common names in the API

**Status:** Proposed, 2026-12-13.

## In one paragraph

`/v1` names several things with words of its own: wakes, shifts, lanes, places, proposals, notices, revisions of an agent, and run outcomes such as `breaker` and `lost`. Each has to be learned before a first call, and the same words become the SDKs' method names. This RFC renames them, once, before the repository is public, to the words developers know from queues, workflow engines and other APIs: triggers, batches, concurrency keys, concurrency limits, approvals, notifications, updating an agent's settings, and outcomes such as `failed` and `timed_out`. Old paths and request fields keep working for the 0.2 releases, marked deprecated, and are removed in 0.3.0. Words with no better common name, such as member, hold, grade and tier, stay and are defined in a glossary.

## Words used here

- **Rename:** a path, operation, field, enum value, tag or setting given a new name, with the same behaviour.
- **Alias:** an old path or request field the server still accepts after a rename.
- **Deprecated:** marked in the OpenAPI description (`deprecated: true`) and answered with a `Deprecation` header (RFC 9745) and a `Link` to the new name.

## Why

1. **The API's words are private vocabulary.** A developer reading `POST /v1/wakes`, `GET /v1/shifts` or `"places": 3` cannot tell what they do without the guide. The same features are called triggers, batches and concurrency limits in Inngest, Temporal, Celery and Kubernetes.
2. **The SDKs repeat them.** Method names come from operation ids: `wake_agent`, `list_shifts`, `revise_agent`. A developer looking for `update_agent` or `create_agent` does not find it.
3. **One thing has several names.** The approvals feature is `/v1/proposals`; the notifications page documents `/v1/notices`; the per-agent concurrency setting is `FELLA_AGENT_PLACES` beside `FELLA_MAX_RUNS`; Compose's settings are `AF_ORIGIN` for `FELLA_ORIGIN`.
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
| `POST /v1/wakes` (`wakeAgent`), `GET /v1/wakes` (`listWakes`) | `POST /v1/triggers` (`triggerAgent`), `GET /v1/triggers` (`listTriggers`) | An event that starts work is a trigger in Inngest, Zapier and GitHub Actions. |
| `GET /v1/shifts` (`listShifts`), the `Shift` record and its `wakes` field | `GET /v1/batches` (`listBatches`), `Batch`, `triggers` | A shift is the run that handles one or more merged triggers: a batch. |
| `/v1/shift-hook` (`getShiftHook`, `setShiftHook`, `removeShiftHook`) | `/v1/batch-hook` (`getBatchHook`, `setBatchHook`, `removeBatchHook`) | Follows the record's name. |
| `/v1/wake-settings` (`getWakeSettings`, `setWakeSettings`) | `/v1/trigger-settings` (`getTriggerSettings`, `setTriggerSettings`) | Follows the record's name. |
| `lane` on triggers and runs | `concurrency_key` | Runs with the same key run one at a time: the concurrency key of Inngest and Trigger.dev. |
| `places` on `PUT /v1/limits/{key}` | `max_concurrent` | A limit on runs at once. |
| `FELLA_AGENT_PLACES` | `FELLA_AGENT_MAX_RUNS` | Pairs with `FELLA_MAX_RUNS`. |
| `/v1/proposals`, `/v1/proposals/{id}`, `/v1/proposals/{id}/decide` and its passkey steps; the `Proposal` record | `/v1/approvals`, `/v1/approvals/{id}`, `/v1/approvals/{id}/decide` and its passkey steps; `Approval` (`listApprovals`, `getApproval`, `decideApproval`) | The feature, its tag, its guide page and the console page are already called Approvals. |
| `/v1/notices` and its routes; `sendNotice`, `listNotices`, `acknowledgeNotices`, `markNoticeSeen`, `getNoticeSettings`, `setNoticeSettings`, `noticeFeed` | `/v1/notifications` and its routes; `sendNotification`, `listNotifications`, `acknowledgeNotifications`, `markNotificationSeen`, `getNotificationSettings`, `setNotificationSettings`, `notificationFeed` | The guide page is Notifications. |
| `PUT /v1/agents/{id}/settings` (`reviseAgent`) | The same path, `updateAgentSettings` | `update` is the common verb; each save still makes a revision, listed by `listRevisions`. |
| Run outcomes `done`, `error`, `stopped`, `refused`, `breaker`, `budget`, `lost`, `time` | `completed`, `failed`, `cancelled`, `blocked`, `guardrail`, `budget_exceeded`, `interrupted`, `timed_out` | The words of job queues and CI systems. `blocked` is a run the pre-flight checks kept from starting; `guardrail` one a guardrail rule stopped; `interrupted` one whose sandbox session was lost. |
| Tags `wakes`, `at-once`, `together`, `telling`, `access` | `durable-runs`, `concurrency`, `collaboration`, `notifications`, `access-control` | Tags are reference URLs and guide slugs; these match the pages' titles. |
| Compose's `AF_LISTEN`, `AF_ORIGIN`, `AF_PROJECT`, `AF_SERVICES`, `AF_TOOLS_URL`, `AF_UID`, `AF_PG_PORT`, `AF_REGISTRY` | `FELLA_` with the same rest | One prefix for every setting. |

### 2. Two additions

- **`POST /v1/agents`** (`createAgent`) adds an agent, as `POST /v1/members` with `kind: "agent"` does today.
- **`GET /v1/agents`** (`listAgents`) lists the project's agents, as `GET /v1/members` filtered to agents does today.

`/v1/members` stays, for people and agents together.

### 3. Kept, and defined in a glossary

These have no better common name, or the common one is taken. The guide gains a glossary page that defines each in one line, and the API reference links to it.

| Word | Meaning |
|---|---|
| member | A person or an agent in the project's organisation. |
| hold | A stop on the project: `stop_all` (the kill switch), `draining` or `paused`. |
| grade | What an agent's settings may use, such as the highest model tier and the most it may spend. |
| tier | A numbered model slot, 0 to 5, that the project maps to a model. A run's `model` and `profile_id` take its place. |
| signal, schedule, timer | As in workflow engines. |
| revision | One saved version of an agent's settings. |

### 4. Compatibility through 0.2

- **Old paths** are aliases of the new ones, answering the same, with `Deprecation` and `Link` headers. The OpenAPI description lists them with `deprecated: true`.
- **Old request fields** (`lane`, `places`) are accepted beside the new ones. Giving both is refused with 400.
- **Responses and enum values** use the new names only. An application that reads `outcome` or `lane` from a response changes when it upgrades.
- **`FELLA_AGENT_PLACES` and Compose's `AF_` settings** are read when the new name is not set, and the server logs a warning at start.
- **The SDKs** are generated from the new names only.
- **0.3.0 removes** the aliases, old fields and old settings. The changelog of 0.2.0 lists every rename with its removal release.

### 5. What is recorded

New audit records use new kinds, such as `trigger.created` and `approval.decided`. Records already in a project's audit chain keep the kinds they were written with, so the chain verifies as before. The guide's audit page lists both for the 0.2 releases.

### 6. Prose in the same release

The same release rewrites the operation summaries that read as prose ("The agents' door to their tools", "A text file's words", "Take an agent's memory out") into plain ones, removes the internal RFC numbers from the public descriptions, and uses response and error in place of answer and refusal. These change no behaviour and need no alias.

## Not in this RFC

- **Library and table names inside the server,** such as the `agent-shift` crate and database tables. They are not part of `/v1`.
- **A versioned API** with dated or numbered versions. `/v1` stays; this is one rename before the API is public.

## What does not change

- Every operation's behaviour, scope and limits.
- `/v1` as the API's prefix.
- Audit records already written.

## Steps

1. **The server:** new paths, operation ids, fields, enum values, tags and settings; old paths, fields and settings as aliases with `Deprecation` headers; `POST` and `GET /v1/agents`. Exit: every route's tests pass under its new name; a call to an old path answers the same with a `Deprecation` header; a request with both `lane` and `concurrency_key` is refused.
2. **The SDKs and the Rust client,** regenerated and updated. Exit: `pnpm generate` and `uv run scripts/generate.py` produce the new names, and each SDK's tests pass against the server.
3. **The console, `fella init` and Compose files.** Exit: the console works against a server with the aliases turned off in its tests.
4. **The guide, the glossary, the README, the examples and the landing page.** Exit: no old name outside the changelog and the compatibility note.
5. **0.3.0:** the aliases, old fields and old settings removed.

## Exit criteria

- A developer finds `trigger_agent`, `update_agent_settings`, `create_agent` and `list_approvals` in either SDK without reading the guide first.
- An application written for 0.1.0 keeps working on 0.2.x, apart from reading the renamed response fields and outcomes, and is told which calls are deprecated.

## Open questions

1. **Aliases or a clean break.** Nothing outside the project's own applications depends on `/v1` yet. A clean break in 0.2.0 is less code; aliases through 0.2 are kinder to applications already written. This RFC proposes aliases.
2. **`grade`.** "Agent role" is clearer to a newcomer but sits beside people's roles (admin, operator, viewer). This RFC keeps grade and defines it.
3. **`done` or `succeeded`.** This RFC proposes `completed`, the word GitHub Actions and most job queues use.
