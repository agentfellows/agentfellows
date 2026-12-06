# For applications

`aw serve` runs sessions for an application over HTTP. Each is the same session `aw run` would run, headless: a prompt in, events as they happen, an output and an outcome out.

```sh
aw serve                     # listens on 127.0.0.1:7171
```

Every request needs the key in `Authorization: Bearer KEY`. It is `AW_API_KEY`, or the key in `~/.agent-workspace/api-key`, made on first use.

## The API

| Request | What it does |
|---|---|
| `POST /v1/sessions` | Start a session from a session file and a prompt. Returns at once, with its ID |
| `GET /v1/sessions/{id}/events?follow=1` | The session's events, streamed as they are written |
| `GET /v1/sessions/{id}/output` | The agent's output |
| `GET /v1/sessions/{id}` | Its state, outcome, tokens and cost |
| `POST /v1/sessions/{id}/revoke` | End it now |
| `GET /v1/sessions`, `/v1/workspaces` | Sessions and kept workspaces |
| `POST /v1/manifests/validate` | Check a session file |

A session can be created with an idempotency key, so a retried request never starts it twice.

## SDKs

The [Go SDK](https://github.com/agentfellows/agent-workspace/tree/main/sdk/go) and the [Rust SDK](https://github.com/agentfellows/agent-workspace/tree/main/sdk/rust) cover the API. Any HTTP client works too.

## What to trust

Your application decides who may start a session and with what session file: `aw serve` trusts whoever holds its key. Listen on `127.0.0.1`, or behind your own authentication. The limits in a session file are enforced whoever wrote it.
