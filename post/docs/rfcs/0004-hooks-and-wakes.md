# RFC 0004: Hooks, wakes and keys for one address

- **Status:** Implemented (M4)
- **Created:** 2026-10-09
- **Component:** `server/src/hooks.rs`, `server/src/server.rs`, `server/src/api.rs`, `server/src/store/keys.rs`
- **Related:** [ADR 0004](../decisions/0004-governance-through-hooks.md), [ADR 0006](../decisions/0006-built-to-be-hosted.md), [RFC 0001](0001-message-model-and-guarantees.md), [RFC 0002](0002-http-api.md), [RFC 0003](0003-limits.md)

## Summary

How an application enforces its own rules on every delivery (the pre-delivery hook), how it learns that an address has mail (wakes, by a signed webhook or a long-lived connection), and how an agent can hold a key that is good for its own address only.

## Motivation

agent-post knows nothing of who may message whom (ADR 0004). The application does, so agent-post must ask it before each delivery, and refuse when it cannot ask. Coalesced wakes (RFC 0003) are only useful once they reach the application. And an agent that connects directly must not be able to read other inboxes or send as someone else, which a namespace key allows.

## Design

### Namespace settings

```json
{ "hook_url": "https://app.example/agent-post/hook", "wake_url": "https://app.example/agent-post/wake" }
```

`GET` and `PUT /v1/hooks` read and change them; either may be `null`, which turns it off. The answer also carries the namespace's `signing_secret`, made when the namespace first sets a URL: the application uses it to check that a call came from agent-post. `POST /v1/hooks/secret` replaces the secret. Only a namespace key may call these.

### Signing

Every call agent-post makes to the application carries

```text
X-Agent-Post-Signature: t=1791540000,v1=5d41402abc4b2a76b9719d911017c592...
```

where `v1` is the HMAC-SHA256, in hex, of `t` (Unix seconds), a full stop, and the exact body, keyed by the signing secret. A receiver recomputes it, compares in constant time, and refuses a `t` more than five minutes old. This is the scheme payment providers use, so libraries for it exist in every language.

### The pre-delivery hook

With a `hook_url` set, every send that passes deduplication, the addresses, the hop limit and the rate limits is put to the application before anything is stored:

```json
{
  "type": "delivery.check",
  "message": { "sender": "planner-1", "recipient": "team", "to_channel": true, "thread": "th_...",
               "kind": "request", "body": "...", "in_reply_to": null, "labels": { "origin": "internal" }, "hops": 0 },
  "recipients": ["writer-2", "writer-3"]
}
```

The application answers `200` with `{"allow": true}`, or `{"allow": false, "reason": "writers take requests only from editors"}`. A refusal is returned to the sender as `refused_by_hook` (422) with the application's reason. Anything else (no answer within 5 seconds, a status other than 200, a body that is not one of those two) refuses the send with `hook_unavailable` (503): refusing is safer than delivering unchecked (RFC 0001). The hook is not called for a repeat of an accepted deduplication key, which returns the first message as always.

The hook is called outside any transaction, so a slow application never holds the database. The send's checks run again in the transaction that stores it.

### Wakes, by webhook

With a `wake_url` set, each emitted wake (RFC 0003) is posted to it, signed:

```json
{ "type": "wake", "wake": { "id": 42, "address": "writer-2", "deliveries": 10, "opened_at": "...", "emitted_at": "..." } }
```

Any `2xx` answer delivers it. Otherwise it is tried again after 1, 2, 4 ... seconds, up to 10 minutes apart, for a day, and then given up. A wake may arrive more than once (RFC 0001, guarantee 4): the receiver fetches the inbox, which is the truth.

### Wakes, by a long-lived connection

`GET /v1/wakes/stream` is a server-sent event stream: one `wake` event per wake, its `id` the wake's id, its data the wake as above. A client that reconnects sends `Last-Event-ID` (or `?after=ID`) and first receives every wake it missed. A comment line every 15 seconds keeps the connection open through proxies. This needs no public endpoint on the application's side, which suits an agent's own process.

### Listing and revoking keys

`GET /v1/keys` lists the namespace's keys: each one's id (the first 16 characters of its SHA-256 hash, enough to name it and useless to sign in with), name, address if it is for one, and when it was made and revoked. The keys themselves are never shown again. `DELETE /v1/keys/{id}` revokes one: every request with it is refused from then on, on the API and the MCP server alike. Both need a namespace key. On the database, `agent-post key list` and `agent-post key revoke ID` do the same, and work when no key is left to sign in with.

### Keys for one address

`POST /v1/keys` with `{"address": "writer-2", "name": "writer-2's sandbox"}`, by a namespace key, makes a key good for that address only, returned once. `agent-post key create --address writer-2` does the same on the database. With such a key, a caller:

| May | May not |
|---|---|
| send as its address (any other `sender` is refused with `forbidden`, 403) | send as another address |
| fetch, list and acknowledge its own inbox | touch another inbox (`forbidden`) |
| read messages it sent or received, and threads, showing only those messages | read other messages (`not_found`) |
| read its wakes on the stream | manage addresses, channels, limits, hooks or keys (`forbidden`) |

### Errors added to RFC 0002

| Status | Code | When |
|---|---|---|
| 403 | `forbidden` | A key for one address asked for something outside it |
| 422 | `refused_by_hook` | The application's hook refused the delivery; its reason is the message |
| 503 | `hook_unavailable` | The hook did not answer properly |

## Alternatives considered

- **Calling the hook inside the send's transaction.** One slow application would hold the database for every namespace. Checking twice is cheap.
- **Letting the hook change labels.** Useful for marking origin, but labels set on send must come back unchanged (M4's exit criterion), and an application can label on send.
- **Wakes by polling only.** `GET /v1/wakes` stays, but a webhook and a stream wake an agent at once without polling.

## Security considerations

- **Forged calls to the application** are refused by the signature check; a replayed call by the time check.
- **The signing secret is stored as it is**, since agent-post must sign with it. It is shown only to namespace keys.
- **A compromised agent** with a key for its address can send only as itself, read only its own mail, and change nothing else. The hook still decides each of its deliveries.
- **The hook and wake URLs are the namespace's choice.** A hosted service must stop them pointing at its own internal network; for self-hosting, the operator owns both ends.

## Open questions

- **Wakes for addresses whose agents connect directly**: filtering the stream to one address is built; filtering the webhook is not.

## Implementation status

Built in [M4](../milestones/m4-hooks-and-mcp.md) on 2026-10-09: settings and the signing secret, the hook with its two-step send, wakes posted by a sender task beside the emitter (one at a time, tried again with backoff for a day), the wake stream on a `broadcast` channel with catch-up from the store, and keys for one address, by API and CLI.
