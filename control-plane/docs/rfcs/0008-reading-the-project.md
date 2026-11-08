# RFC 0008: Reading the project

**Status:** Accepted, 2026-10-25, by the maintainer; built on 2026-10-25.

## Summary

An application built on the server shows its people the whole project: what happened, who did it, what the agents were woken for, what they were told, and whether the server is well. Until now it could not show five things from the server alone. It could not put its own events into the project's audit chain, search the chain, list shifts and wakes, read the prompt a run was given, or tell whether the server's broker and workers are running. This RFC adds a route or an option for each, so the application's console needs no second record beside the server's.

## Why

An application has events of its own: a person signs in to its page, a page is edited, a backup is taken. If they live in the application's database and the server's live in the chain, the person reading the history sees two lists. The application also wants to answer the questions people ask of an agent: why did it run, what was it told, why did its shift not start. The server holds the answers, in the chain, in agent-shift's records and in the run, but gave no way to read them.

## Design

```mermaid
sequenceDiagram
    participant A as the application
    participant S as fella-server
    participant C as the audit chain
    A->>S: POST /v1/audit/events {actor: person ada, action: page.edited}
    S->>C: actor = the key, data.by = person ada
    A->>S: GET /v1/audit?q=ada&area=page&days=7
    S->>A: events whose action, actor, target or data contain ada
    A->>S: GET /v1/shifts, GET /v1/wakes, GET /v1/runs/{id}/prompt
    A->>S: GET /v1/health/parts
```

1. **An application's events in the chain.** `POST /v1/audit/events` (scope `audit:write`, which `*` covers) with `{"events": [...]}`, 1 to 100 events. Each has an `actor` (`kind`, `id`), an `action`, a `target_kind`, a `target_id` and optionally `data`, an object. They are appended in order to the project's chain in one transaction with the same append the server uses for its own events, so the chain's format does not change and either all are recorded or none. The `Idempotency-Key` header applies as it does to every creating route: the same key sent again answers the first answer and appends nothing. The answer is 201 with `{"events": [...]}`, each as `GET /v1/audit` shows it, with its `seq` and `hash`. Nothing else is recorded about the request.
2. **The trust model.** The server cannot know that a person or an agent did what the application says they did. So the chain never claims it. The actor of the event in the chain is the caller, the API key (`{"kind": "key", "id": <key id>}`), exactly as for every other change. The actor the application names is kept in the event's data as `by`, merged into the application's own data. A reader sees both: which key asserted the event, and who it says acted. A data object that already has a `by` field is refused, so the application cannot make its own claim look like the server's, and so is a `data` that is not an object. An application that leaks a key can therefore write events as that key and never as a person the chain itself vouches for.
3. **What is checked.** The action is `noun.verb`: lower-case words of letters, digits and underscores, at least two, joined by dots, 3 to 100 characters, starting with a letter. The actor's fields, `target_kind` and `target_id` are 1 to 200 characters. The data is at most 64 KiB as JSON.
4. **Searching the chain.** `GET /v1/audit` (scope `audit:read`) takes the paging it had, `before` and `limit`, and the filters the library's search supports: `q`, words separated by spaces (at most 10) that must each be in the event's action, actor, target or data, in any case; `area`, the part of the action before its dot; `actor`, the kind of the actor in the chain; and `days`, only events from the last so many days. The answer keeps its shape, `{events, before}`. An application's event is found by the name of the actor it says acted, because `by` is in its data. `GET /v1/audit/areas` answers `{"areas": [{"area", "events"}]}`, most events first, for a search's choice of area.
5. **Shifts and wakes.** `GET /v1/shifts?agent_id=&limit=` and `GET /v1/wakes?agent_id=&limit=` (scope `runs:read`) list the newest first, 20 unless `limit` says, 100 at most. Without `agent_id` they list every agent of the project; with it, that agent's, and an agent of another project is not found. agent-shift keeps one set of tables for every project on the database, so what is listed is narrowed to the project's own agents. A shift has its `key`, `agent_id`, `status`, `attempt`, what the agent's pre-flight said (`gate`) and why (`gate_reason`, for a refused or deferred shift), its `outcome`, `wait_key`, `started_at`, `ended_at` and the wakes it answered. A wake has its `id`, `source`, `key`, the `task`, `labels`, `data`, `prepare` and `escalation_id` it carried, `created_at` and the `shift` that answered it, none while it waits. agent-shift gained `Runtime::wakes` to read wakes back, with the shift that answered each.
6. **The prompt a run was given.** `GET /v1/runs/{id}/prompt` (scope `runs:read`) answers `{"prompt": ...}`: the text the session was started with, the agent's instructions, the memory pack and the task, with the lines about its tools. It is not rebuilt: the server keeps the text at the start, in a column of the run (schema version 19), before it makes the session, because the instructions can be revised afterwards and the pack depends on the memory of that moment, so a text built again later would not be what the agent was told. A start repeated after a crash keeps the first text, which is what the session made the first time was given. A run that has not started a session, and a run imported from elsewhere, have none: not found.
7. **Health.** `GET /v1/health` stays `{"ok": true}` for probes and needs no key. `GET /v1/health/parts` (any valid key or a person's session) answers `{"parts": [{"name", "status", "detail"}]}` with `status` `ok`, `down` or `not set up`: the database, the broker (asked as `GET /v1/connectors` asks it, never showing a secret), agent-shift's worker, agent-herald's worker, and the three jobs the server's worker runs, the runs, the event webhook and the escalation check, each judged by when it last finished a turn.

## Added on 2026-11-07: areas together, and the routine

A console that shows the chain to a person groups its areas into a few headings (agents' work, keys, connections), so `area` takes several, separated by commas, for an event in any of them. An application that polls a connection with its own key writes two events a call, `connector.called` by the key and `secret.used` with the key as holder; on a busy project they are most of the chain and bury what agents and people did. `routine=false` leaves those two out, and only those: an agent's calls are `tool.called`, and a key a run uses has the run as holder, so neither is ever routine. `GET /v1/audit/areas?days=N` counts the last N days, each area with `routine`, how many of its events are routine, so a console can say how many it hides. `from` and `to` (RFC 3339, `to` excluded) take the place of `days` on both, so a console's chart of busy days can open one day's events and count its areas.

## Not in this RFC

- **Signing the application's events** so a reader can prove which application asserted them. The key is the proof the server has; a signature would need the application to hold its own signing key.
- **Reading the chain by id or by hash.** A page of events and a search are enough for a console.
- **A way to restart a part** from the health route. It tells; the operator acts.
