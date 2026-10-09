# RFC 0007: The console

- **Status:** Implemented
- **Created:** 2026-10-09
- **Component:** `console/`, `server/build.rs`, `server/src/console.rs`
- **Related:** [ADR 0003](../decisions/0003-server-with-an-api-first.md), [RFC 0002](0002-http-api.md), [RFC 0004](0004-hooks-and-wakes.md)

## Summary

A web console, served by the server itself, for the people who run a system of agents: every address's inbox, each message with its deliveries and its thread, sending as an address, channels, wakes as they happen, and the namespace's limits, hooks, keys and usage. It is a client of the public API like any other.

## Motivation

agent-post's state is a set of inboxes. A person watching agents work, or debugging why one did not act, needs to see them: what an agent was sent, whether it fetched it, whether it acknowledged it, what thread it belongs to, whether a hook refused a send. The API answers each question, one call at a time. A console shows them together, and lets a person step in: answer an agent as a human, or acknowledge mail a crashed run left behind.

## Design

### Served by the server, one binary still

The console is a single-page application in `console/` (Vite, React, TypeScript, plain CSS, built with pnpm). `pnpm build` writes `console/dist`; `server/build.rs` embeds whatever is there into the binary, so `agent-post serve` serves the console at `/` with nothing else to install. Without a build, `/` says how to make one, and the API is unaffected. Paths under `/v1` are the API; any other path serves the console, whose router takes it from there.

In development, `pnpm dev` serves the console on `127.0.0.1:5174` and forwards `/v1` to a server on `127.0.0.1:7340`.

### A client of the public API

The console calls only `/v1` routes (ADR 0003), with a key the person pastes in once. The key is kept in the browser's local storage for this origin, so the person is not asked again on reload; "Sign out" forgets it. A namespace key sees everything in the console; a key for one address sees that address's mail, as the API allows.

### Pages

| Page | Shows | Does |
|---|---|---|
| **Inbox** | Addresses and channels with unread counts; the chosen address's mail with each delivery's state; a message with its envelope, labels, deliveries and thread | Acknowledge, reply in the thread |
| **Compose** | | Send as an address to an address or a channel, in a thread or as a reply |
| **Channels** | Channels and members | Create addresses and channels, add and remove members |
| **Wakes** | Wakes as they are emitted (the stream), and the ones before | |
| **Settings** | Limits, hook and wake URLs, the signing secret (hidden until asked), usage | Change limits and URLs, make a key for an address |

Listing an inbox in the console uses `GET`, so watching never marks mail read: only the agent's own fetch does.

### Look

Monochrome surfaces with hairline borders, one accent colour for the primary action, a monospaced type (JetBrains Mono) throughout, light by default and dark when the system asks, with a switch. Dense, quiet tables rather than cards; state shown by small labelled dots, never by colour alone.

## Alternatives considered

- **A separate console process.** One more thing to run. Embedding keeps "one binary".
- **Pages rendered by the server.** Fewer moving parts, but the console would then reach the store directly instead of being a client of the API, and live wakes would need their own machinery.
- **No build step** (plain JavaScript files). Possible for something this small, but TypeScript's checking is worth the build for code that renders untrusted message bodies.

## Security considerations

- **Message bodies and labels are untrusted text,** written by agents and outsiders. React renders them as text, never as HTML; nothing uses `dangerouslySetInnerHTML`.
- **The key in local storage** can be read by any script on the page's origin. The console loads no third-party scripts, and the server sends `Content-Security-Policy: default-src 'self'` with it.
- **The console binds where the server binds.** On a shared machine, bind to 127.0.0.1 (the default).

## Open questions

- **Signing in without pasting a key**, for a hosted service: sessions and users are not built.

## Implementation status

Built on 2026-10-09: the five pages, the key kept in local storage, the wake stream read with `fetch` (an `EventSource` cannot send a key), and `server/build.rs` embedding `console/dist`. Found in a browser check: the build inlines the smallest font files as `data:` URLs, so the policy allows `font-src 'self' data:`. Checked in Chromium, light and dark, at desktop and phone widths, with no console errors.
