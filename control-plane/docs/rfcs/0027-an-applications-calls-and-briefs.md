# RFC 0027: An application's calls and briefs

**Status:** Accepted, 2026-11-11. The maintainer asked for it. Built on 2026-11-11. Builds on [RFC 0009](0009-connections-application-calls-and-provider-keys.md) (an application's calls of a connector's action), [RFC 0011](0011-deciding-with-or-without-a-passkey.md) (deciding a proposal), [RFC 0005](0005-the-event-webhook.md) (the event webhook) and [RFC 0025](0025-briefs.md) (briefs).

## Summary

An application that runs a business's repeated work keeps its own workflows: a research desk, a recycling business, a support queue. Each step may call an outside service, ask a person, or hand a piece of work to a team of agents. AgentFellows holds none of those workflows. It gives the application four generic things it was missing:

1. A **dry run** of one call: everything checked, nothing done.
2. A way for an application to **propose** a call that waits for a person's approval, and to read what came of it.
3. **Briefs** opened, read and stopped with an API key.
4. Connectors the armory lacked: Gmail, Google Sheets, and opening a GitHub issue (see the armory's README).

## Where things stand

Read from the code on 2026-11-11.

| What | Today |
|---|---|
| An application's call | `POST /v1/connections/{name}/calls` runs one connector action with a key holding `connectors:call`, only for actions a person listed for applications, never one that needs approval |
| A call that needs approval | Refused, with "propose it as an agent does"; and `PUT .../application-actions` refuses to list such an action |
| Proposals | Made only by the agent gateway, so each has a run and an agent member; decided by a person, then done by the broker |
| Briefs | Every route asks for a signed-in person and refuses an API key |
| The event webhook | Delivers every audit event, filtered by prefix; `proposal.*` and `brief.*` events carry the record's id as their target |

## The proposal

### 1. A dry run
`POST /v1/connections/{name}/calls` takes `dry_run: true`. The action must exist, a person must have allowed it for applications, the input must fit its schema, and the connection must be within its limits, exactly as for a real call. Nothing is done: no grant, no request to the service, no proposal. The answer is

```json
{ "dry_run": true, "action": "gmail.send", "input": { }, "level": "write",
  "would": "It would do \"Send an email\" (gmail.send) on the gmail connection now, a write action, with this input; nothing was done and no key was used." }
```

It is recorded as `connector.dry_run` (the action, whether it was a proposal, never the input), not as `connector.called`. The limits count `connector.called`, so a dry run uses none of them. An application may therefore dry-run a whole workflow's calls before it starts.

### 2. An application proposes a call
The same route takes `propose: true`. We chose a flag on the one route over a sibling route (`/proposals`) for three reasons: the checks are the same as a call's and should not drift apart; the scope is the same, `connectors:call`; and the dry run combines with it (`dry_run` and `propose` together check a proposal and make none). A sibling route would have had to repeat each of those.

- **Allowed for any action a person listed for applications,** including one that needs approval. `PUT .../application-actions` now accepts those. Such an action is **only ever proposed**: a call without `propose: true` is refused, saying so. The connection list names them in `application_proposed`.
- **The proposal has no run and no agent.** `run_id` and `agent_id` are empty; `proposed_by` names the proposer, `{ "kind": "key", "id": ... }` for an application, `{ "kind": "agent", "id": ... }` for an agent's (derived from the agent for the proposals that already exist).
- **It is answered `202`** with the proposal, pending. It appears in `GET /v1/proposals` like any other.
- **A person decides it as today:** the passkey ceremony, or a session where the tool was set to decide with one. A key never decides. The grade rule (`may_decide`) applies by the tool's name. A proposal waits as long as the tool's catalog entry says, or 48 hours when the project never added the tool for agents.
- **On approval the server does the call** as it does an approved agent's proposal: a grant for the proposal alone, five minutes, the broker performs, the grant revoked. Before it does, it checks that the action is still allowed for applications; if a person has since removed it, the approval is recorded and the proposal's `failure` says why it was not done.
- **The outcome is on the proposal.** `GET /v1/proposals/{id}` (scope `proposals:read`) holds `status`, and once the server has acted, `done_at` with `result` (the action's answer) or `failure`. A declined or expired proposal is never done.
- **The call is counted.** An approved application proposal is recorded as `connector.called` by the key, with the proposal's id, so the connection's limits count it as they count a direct call. The limits are checked when the application proposes, as for a call.
- **Events.** The existing webhook already delivers what an application needs, with the proposal's id as the target: `proposal.made` (actor the key), `proposal.approved` or `proposal.declined` (actor the person, with how they decided), `proposal.expired`, and `proposal.done` (actor the server, with the failure if any). An application filtering by prefix uses `proposal.`. None carries the arguments or the answer.

### 3. Schema
Version 35 makes `proposals.run_id` and `proposals.member_id` nullable and adds `proposed_by_kind` and `proposed_by_id`, with a check that a proposal has either both its run and its agent or neither and a proposer. This takes away a guarantee older releases read, so `OLDEST_READER` is raised to 35 in the same release, as [ADR 0001](../../../docs/decisions/0001-schemas-only-add.md) says a migration that takes something away must. Going back to a release before this one needs the database restored.

Escalations of a proposal waiting too long (RFC 0004) work for these too: the title says an application asks, and no agent's group is named.

### 4. Briefs by key
Two new scopes: `briefs:write` opens and stops a brief, `briefs:read` lists briefs and reads a brief and its entries. The actor recorded is the key. Saying something on a brief and deciding its proposal (approve or return) stay a signed-in person's: the application opens the work and reads where it stands, and a person judges what comes of it.

A brief stopped by a key is told to nobody (the key knows), and its reason reads "stopped by an application". `brief.opened`, `brief.stopped` and `brief.decided` already carry the brief's id as target, so an application follows a brief through the event webhook by that id.

### 5. Not decided here
Notifying people when an application proposes. A proposal is listed for people who decide, and escalates if it waits past the project's limit. A notice for each can be added when someone needs it.

## Built on 2026-11-11

- `connectors::dry_run`, `connectors::propose`, `proposals::create_for_application`, and `carry_out` doing an application's proposal; `POST .../calls` with `dry_run` and `propose`.
- Schema version 35, `OLDEST_READER` 35.
- The scopes `briefs:read` and `briefs:write`, and the five brief routes that took a person now taking either.
- The client's `dry_run_connection`, `dry_run_proposal` and `propose_connection`; the SDK types regenerated from `openapi.json`.
- Tests in `server/tests/api.rs`: an application proposes a call and reads its outcome, a dry run does nothing, an application opens, reads and stops a brief.
