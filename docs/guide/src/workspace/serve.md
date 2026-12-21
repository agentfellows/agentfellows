# Run sessions from your application

`aw serve` runs sessions for an application over HTTP. Each one is the same session `aw run` would run, headless: a prompt goes in, and you get events as they happen, an output and an outcome.

```sh
aw serve                     # listens on 127.0.0.1:7171
```

Every request carries the key in `Authorization: Bearer KEY`. The key is `AW_API_KEY`, or the key in `~/.agent-workspace/api-key`, which is made on first use.

## The API

| Request | What it does |
|---|---|
| `POST /v1/sessions` | Start a session from a session file and a prompt. It returns right away, with the session's ID |
| `GET /v1/sessions/{id}/events?follow=1` | Streams the session's events as they are written |
| `GET /v1/sessions/{id}/output` | Returns the agent's output |
| `GET /v1/sessions/{id}` | Returns the session's state, outcome, tokens and cost |
| `POST /v1/sessions/{id}/revoke` | Ends the session now |
| `GET /v1/sessions`, `/v1/workspaces` | Lists sessions and kept workspaces |
| `POST /v1/manifests/validate` | Checks a session file |

You can create a session with an idempotency key, so that a retried request never starts it twice.

## SDKs

The [Go SDK](https://github.com/agentfellows/agent-workspace/tree/main/sdk/go) and the [Rust SDK](https://github.com/agentfellows/agent-workspace/tree/main/sdk/rust) cover the API, and any HTTP client works too.

## Who can start sessions

Your application decides who may start a session and with what session file, because `aw serve` trusts whoever holds its key. It's best to listen on `127.0.0.1`, or behind your own authentication. The limits in a session file are enforced whoever wrote it.

## Next steps

- See what keeps a session contained in [Security](security.md).
- Let AgentFellows run sessions for you, with people, budgets and approvals, from [Create and run agents](../agents.md).
