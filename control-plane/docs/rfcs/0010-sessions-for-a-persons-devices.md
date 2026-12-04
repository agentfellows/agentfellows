# RFC 0010: Sessions for a person's devices

**Status:** Accepted, 2026-10-26, with every question answered as recommended. Built.

## Summary

A person signed in with a passkey may give one of their own devices, such as a menu bar app or a phone, a session of its own on the server, without a passkey on that device. The device session is named, listed, ended by the person at any time, lasts longer than a passkey session while it is used, and may do what reading and acknowledging needs but nothing that changes who may act or what keys are kept. A passkey session is renewed while it is used too, so a person working through the day is not signed out of the server while still signed in to the application.

## Why

A person's session on the server comes only from a passkey ceremony, and lasts 12 hours. Two things follow for an application built on the server.

1. **An app on the person's other device has no session.** An application signs its own app in through the browser: the app shows a code, the person, signed in, allows it, and the app gets the application's session. It cannot get the server's, because the device has no passkey to sign in with. So everything the server keeps for a person, their notices above all, is out of the app's reach. A menu bar app that should show a person's notices the moment they are sent cannot read them.
2. **A passkey session ends in the middle of the day.** An application's own session usually lasts longer than 12 hours. After 12 hours the person is still signed in to the application, but every request it passes to the server as the person is refused, until they sign out and in again.

## Device sessions

```mermaid
sequenceDiagram
    participant D as the person's device
    participant A as the application
    participant P as the person, in a browser
    participant S as fella-server
    D->>A: start sign-in
    A-->>D: a code to show
    P->>A: allow the code (signed in, with a server session)
    A->>S: POST /v1/sessions {name} with the person's session
    S-->>A: a device session, shown once
    D->>A: claim
    A-->>D: the application's session, holding the device session
    D->>A: read notices
    A->>S: GET /v1/notices with the device session
```

1. **Issued by a passkey session.** `POST /v1/sessions` with `{name}` (1 to 60 characters, such as `Menu bar app`), by a person's session from a passkey only, answers a new session for the same person, its token shown once. Audited `session.issued` with the name, never the token. A device session cannot issue another, and an API key cannot issue one.
2. **What it may do.** Everything a person's session may, except: issue sessions, add or remove passkeys, make or revoke API keys, set or remove a connection's keys or a setting that says where a key is sent (`sends_key`), and invite people. Deciding a proposal already needs the passkey's signature in its own ceremony, so a device session cannot decide one either. Reading the project, reading and acknowledging one's notices, setting one's quiet hours and marking escalations seen are allowed. **Changed on 2026-12-04:** a list of what it may do replaces this list of exceptions, which each new setting slipped past. It reads, starts and stops runs, answers escalations, sends signals, and works with files, rooms and briefs. Everything else needs a passkey's session: agents' settings, tools, skills, notes and memory, schedules, policies, holds and the webhook secret.
3. **Listed and ended.** `GET /v1/sessions` lists the person's open sessions, passkey and device, with their names, when each was made and last used, and which is the caller's. `DELETE /v1/sessions/{id}` ends one (`session.ended`); a person may end any of their own, and ending a passkey session does not end the device sessions it issued.
4. **How long.** A device session lasts 30 days from when it was last used, and at most 90 days from when it was issued; then the person allows the device again.

## Renewed passkey sessions

A passkey session lasts 12 hours from when it was last used, rather than from when it was made, and at most 7 days from the ceremony. A session that is used every few hours is never ended in the middle of work; one left alone ends as before.

## What is built

In this order, each with its tests: renewing sessions while they are used; device sessions with what they may not do; listing and ending sessions; the client's and the SDK's methods.

Built on 2026-10-26: schema version 22 (each session's id, a device session's name and the session that issued it, and when each was last used), renewal on use written at most once a minute, `POST`, `GET /v1/sessions` and `DELETE /v1/sessions/{id}`, `session.issued` and `session.ended` in the chain, the refusals for a device's session, the client's `issue_session`, `sessions` and `end_session`, and the SDK regenerated. Decided in building: a session's `expires_at` is the longest it may last, fixed when it opens, and only `last_used_at` moves, so the server's database role, which may write that column, can never keep a session open past its longest; registering a passkey opens a passkey session as signing in does, so a person's list shows both; checking a connection's key stays allowed to a device, as it changes nothing.

**Exit:** a device session issued by a person's passkey session reads and acknowledges that person's notices and is refused adding a passkey; ending it refuses its next request; a passkey session used every hour for 13 hours is still accepted.

## Not in this RFC

- Signing in to the server with a passkey on the device itself.
- Sessions for anyone but the person who issues them.
- Pushing notices to a device through Apple's or Google's services.

## Questions

Answered on 2026-10-26, each as recommended.

1. **What a device session may do:** read and acknowledge, as above, or everything a passkey session may? Recommended: as above, so a lost device cannot change who may act or what keys are kept.
2. **How long a device session lasts:** 30 days from last use, at most 90, or fixed at 30 days? Recommended: 30 from last use, at most 90, so a device in daily use is not signed out monthly.
3. **Passkey sessions:** renewed while used, 12 hours from last use and at most 7 days, or kept at 12 hours from the ceremony? Recommended: renewed, since an application's own session outlives 12 hours and the person is otherwise refused mid-day.
4. **Issuing:** a route the application calls with the person's session (`POST /v1/sessions`), or the device signing in through the server's own pages? Recommended: the route, so the application keeps its own sign-in flow and the server needs no pages.
