# RFC 0003: The TypeScript SDK and the demo app

**Status:** Accepted, 2026-10-24, every question answered as recommended, the demo in `examples/`; built on 2026-10-24: [`sdk/`](../../../sdk/) and [`examples/news-desk/`](../../../examples/news-desk/). The first application on the server, as [RFC 0001](0001-server-and-api.md) asks: "one agent, a daily budget, web search, one webhook tool, a proposal and its audit log, built with the SDK from a fresh clone."

## Summary

Two things, in order. `@agentfellows/sdk`, a TypeScript package whose types are generated from `openapi.json` and whose few helpers an application needs beside them (checking a webhook call's signature, idempotency keys, a person's passkey steps) are written by hand. Then a demo app, a small news desk, built only with that package: an agent, Ada, searches the web, drafts a post through the app's own webhook tool, and proposes publishing it; a person approves it with their passkey on the app's page, and the page shows the audit log.

## Why

Every step of RFC 0001 so far is tested from Rust, against the server. Nothing yet shows that an application written by someone else, from the description alone, can do the whole of it: the organisation, an agent, a run, a tool of its own, a connector, a proposal decided by a person. The demo app is that proof, and the SDK is what such an application would use.

## The SDK

- **Where:** `sdk/` in this repository, the package `@agentfellows/sdk`, not published while releases are parked.
- **Generated types.** `openapi-typescript` turns `openapi.json` into one file of types, kept in the repository; a check fails when it differs from what the description makes, so the two never drift.
- **A thin client.** `openapi-fetch`, one small dependency, gives each operation typed by its path, method, body and answer, over the platform's own `fetch`. `createClient({ baseUrl, key })` sets `Authorization: Bearer` with an API key or a person's session.
- **Written by hand, small:**
  - `verifyWebhook(secret, header, body)`: the `Fella-Signature` check, with Web Crypto, in constant time, five minutes' tolerance, as the server's `verify`.
  - `idempotencyKey()` and a way to send one with any create.
  - The passkey steps for a person: sign-in and deciding a proposal, the browser half (`navigator.credentials`) with the encoding WebAuthn needs.
- **Tests:** against a running `fella-server` on a fresh database, as the Rust tests run, with Vitest.

## The demo app

A news desk, in `examples/news-desk/`, built with the SDK alone; `examples/` is where applications built on AgentFellows live, this one first:

- **Ada**, one agent, on the local model agent-workspace serves through Ollama, with a daily budget of $1. Built on `qwen3.5:9b`: tried on 2026-10-24, `qwen2.5:7b` answers tool calls with nothing through Ollama, and `qwen3:14b` drafted nothing in three runs, while `qwen3.5:9b` drafted and proposed in about three runs of four.
- **Her tools:** `web.search` (the connector, through Brave), `posts.draft` (the app's webhook tool: it keeps a draft and answers its id) and `posts.publish` (a webhook tool that needs approval: it marks a draft published). Drafts are kept in a JSON file, so one waiting for approval outlives a restart.
- **The page**, one HTML file served by the app: ask Ada for a post on a topic, watch her run, see the proposal to publish, approve or decline it with a passkey, and read the project's audit log.
- **The app:** one Node process in TypeScript, run with Node's own type stripping, no build step and no framework: its webhook endpoints (each call's signature checked), the page, and a few routes the page calls, which use the SDK with the app's API key. Drafts are kept in memory; the demo needs nothing more.
- **From a fresh clone:** built as one `fella.toml`, so `fella up` starts every part in order, `fella-server init --key-file` keeping the project's key in a file only its owner reads; originally proposed as the README's steps, each one command: Postgres, `fella-server migrate`, `init` and `serve`, `fella-broker serve`, agent-workspace in front of Ollama, then `pnpm demo`, which sets up the project's organisation, tools and agent through the API on its first start. The person gives the Brave key on the page once, signed in.

**Exit:** from a fresh clone, following the README, a person asks Ada for a post, sees her search and draft, approves the publish with a passkey, and finds every step in the audit log; and the SDK's tests pass against a running server.

## Not in this RFC

- Publishing the package, and SDKs in other languages.
- Live run events in the page by server-sent events: the page asks every second, until `/v1` streams them.
- A hosted demo.

## Questions

Answered on 2026-10-24: 1, 2 and 4 as recommended; 3 as recommended, the app in an `examples/` folder.

1. **The SDK first, then the demo built on it,** both here? Recommended: yes, as RFC 0001 says "built with the SDK".
2. **Generated types with `openapi-typescript`, the client on `openapi-fetch`,** or a client written by hand? Recommended: generated, so it cannot drift from the description; `openapi-fetch` is about 6 kB with no dependencies of its own.
3. **The demo as one plain Node process and one HTML page,** or a Vite and React app like the consoles? Recommended: plain, so the whole app fits in a few files a newcomer can read in one sitting.
4. **The model:** the local one through Ollama, `qwen2.5:7b`, free and on the person's own machine? Recommended, with any provider profile working the same.
