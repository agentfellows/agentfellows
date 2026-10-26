# RFC 0011: Deciding with or without a passkey

**Status:** Accepted, 2026-10-26, with every question answered as recommended. Built.

## Summary

Each tool that needs approval says how its proposals are decided: with the person's passkey, as every proposal is now, or with any of the person's sessions, a device session included. Passkey stays the default for every tool, old and new. Only a person may lower a tool to a session, and only with a passkey ceremony that signs that change; an application's key may raise a tool back to passkey but never lower it. The server also offers a confirm ceremony: a passkey assertion that signs a short description of something the application does itself, so an application can ask for a passkey on its own actions without keeping passkeys.

## Why

Deciding a proposal takes a passkey assertion in its own ceremony (RFC 0001). That is right for an action that changes who works or what money is spent, and too much for one a person approves many times a day.

1. **Some approvals are frequent and low in risk.** An agent that drafts short public posts may propose several a day. The person reads each one and approves it; touching a passkey each time adds nothing the reading did not, and the person approves fewer of them.
2. **A person's device cannot decide.** A device session (RFC 0010) is refused anything that needs a passkey, and a menu bar app or a phone's app often cannot run a passkey ceremony at all: its web view may have no WebAuthn, or its passkeys belong to another address. So a notice that says a post waits cannot be answered where it is read.
3. **An application's own approvals have no passkey.** An application may keep approvals of its own that are not proposals, such as one made by a person through the application's API rather than by a run. It holds no passkeys, so it cannot ask for one before doing such a thing.

## How a tool is decided

Each tool in the catalog gains `decide_with`: `passkey` or `session`. It means something only for a tool that needs approval.

```mermaid
flowchart TD
    P[a proposal waits] --> T{its tool's decide_with}
    T -- passkey --> C[decide/start and decide/finish: the passkey signs this decision]
    T -- session --> S[decide: any session of a person who may decide it]
    C --> D[proposal.approved or proposal.declined]
    S --> D
```

1. **`passkey`, the default.** As now: `POST /v1/proposals/{id}/decide/start` and `/decide/finish`, the passkey signing the proposal and the decision.
2. **`session`.** `POST /v1/proposals/{id}/decide` with `{decision}` (`approve` or `decline`), by a person's session, a passkey session or a device session, decides it as that person. The grade's `may_decide` applies as it does now. An API key alone still cannot decide anything, and `decide` on a `passkey` tool's proposal is refused with 403 `passkey`, so an application can tell the person to use their passkey.
3. **The ceremony still works for a `session` tool.** An application may always ask for the passkey; a decision signed by a passkey is never refused for being more than was needed.
4. **The chain says how.** `proposal.approved` and `proposal.declined` gain `with`: `passkey`, `session` or `device`, so a reader of the chain can tell a decision touched by a passkey from one made by a session, and which.

## Who sets it

Lowering a tool is a person's choice, made with their passkey; raising it is always allowed.

1. **Lowering, to `session`.** `POST /v1/tools/{name}/decide-with/start` with `{decide_with: "session"}` and `/finish` with the assertion, a passkey ceremony whose purpose names the tool and the new value, by a person whose grade may decide that tool. Audited `tool.decide_with_set` with the tool, the old value and the new.
2. **Raising, to `passkey`.** `PUT /v1/tools/{name}/decide-with` with `{decide_with: "passkey"}`, by any person's session or the application's key, needs no ceremony: it only asks more. Audited the same way.
3. **The catalog's own updates leave it alone.** Adding a tool sets `passkey`; updating a tool by its definition, as an application does at each start, never changes `decide_with`, so an application that puts its catalog on the server does not undo the person's choice, and a stolen key cannot lower a tool.

## The confirm ceremony

`POST /v1/confirm/start` with `{what}` (1 to 200 characters, such as `Hire Rosa as a writer`), by a person's passkey or device session or by the application's key naming `person_id`, answers a ceremony for that person's passkeys. `POST /v1/confirm/finish` with the ceremony and the assertion answers `{person_id, what, confirmed_at}` and records `person.confirmed` with `what`. The application calls both itself and acts only on the answer it was given, so the passkey signed exactly the words the application showed. It changes nothing on the server; it is how an application asks for a passkey on its own actions, the same ceremony as deciding with a different purpose.

## What is built

In this order, each with its tests: `decide_with` in the catalog, schema and client; `decide` for a `session` tool and its refusal for a `passkey` one; `with` in the decision events; lowering by ceremony and raising by session or key; the confirm ceremony; the client's and the SDK's methods.

Built on 2026-10-26: schema version 23 (each tool's `decide_with`, `passkey` for every tool already there), `decide`, lowering and raising, `with` in `proposal.approved` and `proposal.declined`, the confirm ceremony with `person.confirmed`, the client's `decide`, `require_passkey`, `start_decide_with`, `finish_decide_with`, `start_confirm` and `finish_confirm`, and the SDK regenerated. Decided in building: the confirm ceremony takes the scope `proposals:read` from a key, as deciding does; the client's `Tool` reads `decide_with` but never sends it.

**Exit:** a tool lowered to `session` by its person's passkey has its next proposal approved by that person's device session and done; a `passkey` tool's proposal is refused at `decide`; the application's key is refused lowering a tool, and its catalog update leaves a lowered tool lowered; a confirm ceremony answers the words it signed and is in the chain.

## Not in this RFC

- Approving a proposal from a notification without any session, such as by a link in an email.
- A rule that sets `decide_with` by what the proposal says, such as its amount or whether its run read something untrusted.
- Keys held in a device's own secure hardware, which could sign a decision without a passkey ceremony in a web view.

## Questions

Answered on 2026-10-26, each as recommended.

1. **Where the choice is kept:** per tool, or per person or grade? Recommended: per tool, as approval itself and its hours are, so one choice covers everyone who decides that tool and the grade's `may_decide` still says who.
2. **Lowering:** a passkey ceremony signing the change, or any passkey session? Recommended: the ceremony, so the one change that lets a lost device approve something is itself signed by the passkey, and a device session can never make it.
3. **Device sessions:** may they decide a `session` tool's proposal, or only passkey sessions? Recommended: they may; answering from a device is the main reason for `session`, and the person can end a device session at any time (RFC 0010).
4. **Untrusted input:** should a proposal whose run read something untrusted always need the passkey, whatever the tool says? Recommended: no, the tool's choice stands and the proposal shows `untrusted` as now; tools that are approved often, such as posts drafted from what an agent read, would otherwise always need the passkey, and the person reads the proposal before deciding either way.
5. **The application's own actions:** a confirm ceremony that signs the application's words, or proposals the application makes without a run? Recommended: the confirm ceremony; it is small, keeps the application's own approvals in the application, and needs nothing on the server but the ceremony and its record.
