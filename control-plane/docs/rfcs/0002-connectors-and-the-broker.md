# RFC 0002: Connectors and the broker

**Status:** Accepted, 2026-10-24, with every question answered as recommended; built on 2026-10-24. Completes step 4 of [RFC 0001](0001-server-and-api.md): its last exit, a connector action called by an agent.

## Summary

A connector is an outside service agents act on, such as web search, Bluesky or GitHub, described by a manifest: the keys it needs, the hosts it reaches, and its actions with their schemas. Its actions become tools in a project's catalog. When an agent calls one, the gateway checks it as it checks every call, and then asks `fella-broker`, a separate program and the only one that reads keys, to do that one action with a grant made for the run. The broker answers the outcome, never the key.

## Why

RFC 0001's catalog has three kinds of tool. Webhook tools are the application's own actions and are built. Connector actions are the other half: the actions every agent application needs and should not write again, each needing a key the agent must never hold. The rule that only one program reads secrets is already the runtime library's (`secrets::Sealed` for every other program); this RFC gives the server that one program, and the contract each connector meets.

## A connector's manifest

The manifest is data, written once for each connector, and served at `GET /v1/connectors` with whether each key is set in the project (never its value).

| Field | Example, web search |
|---|---|
| `name` | `web` |
| `secrets` | `brave_search_api_key` |
| `hosts` | `api.search.brave.com` |
| `actions` | `web.search`: `{query, count, freshness}` in, a list of results out, as JSON Schema |
| `outside` | true: its answers come from anyone on the web |
| `needs_approval` | the actions that need a person by default; none for search, `bluesky.post` for Bluesky |
| `limits` | calls per project per minute and per day |

The adapter is the Rust code that does an action: the runtime library's `web`, `bluesky` and `github` clients today. Connectors are built in and compiled into the broker; connectors written by others wait for their own RFC, as decided on 2026-10-22.

## A call to a connector action

```mermaid
sequenceDiagram
    participant A as Ben (agent, in the sandbox)
    participant G as Tool gateway (fella-server)
    participant B as fella-broker
    participant X as Brave Search
    A->>G: tools/call web.search {query}
    G->>G: tool given? schema? guardrails? limits?
    G->>B: perform web.search for run R
    B->>B: redeem run R's grant, read the key
    B->>X: HTTPS, the key added here only
    X-->>B: results
    B-->>G: results, any trace of the key removed
    G-->>A: results; tool.called and secret.used in the audit chain
```

1. **The catalog.** A project adds a connector action as a tool of kind `connector` by its name, `web.search`. Its schema, `outside` and default approval come from the manifest; the project may make an action need approval, never the opposite.
2. **Grants.** When a run starts, the server makes an agent-coffer grant for each key its connector tools need: holder `run:<id>`, the one tool, for the run's time limit (at most an hour, agent-coffer's longest). They are revoked when the run ends and by the kill switch. An approved proposal gets a grant of its own, for five minutes, holder `proposal:<id>`.
3. **The gateway** checks the call as for any tool, then the manifest's limits, counted from the project's calls in `tool_calls`. An allowed call is sent to the broker.
4. **The broker** redeems the grant, reads the key, does the action through the adapter, removes the key's value from anything it answers, and records `secret.used` with the grant, the tool and the run. A call with no live grant is refused.

## The broker

`fella-broker` is the second program in the server's crate. It holds the only reading secret store (the Keychain on a Mac, Google Secret Manager or a file elsewhere, as `secrets::SecretStore` has them), and `fella-server` holds `Sealed`. The two speak HTTP over a Unix socket in a directory only their user may open, so nothing on the network or in a sandbox can reach the broker. Its requests: perform an action on a grant; put, check or remove a key; and the store's status. None answers a value.

On a Mac this is also what keeps the Keychain's question to one program: the person allows `fella-broker` once, and a flaw in `fella-server` still cannot read a key.

## Keys

- **Per project.** A key's name in the store is the project's id and the manifest's name, `<project id>-brave_search_api_key`, so one server's projects never share a key by accident.
- **Put by a person.** `PUT /v1/connectors/{name}/secrets/{secret}` takes a key from a person's session only; the server passes it to the broker without keeping or logging it, and records `secret.set` without the value. `POST .../check` asks the broker to try it (`secret.checked`), and `DELETE` removes it (`secret.removed`).

## What is built first

`web.search` through Brave, which the demo app uses: its manifest, the broker with perform, put, check and remove, grants for runs, and the catalog's connector tools. Bluesky (search, post with approval) and GitHub follow with their manifests, each a small change once the contract exists. Built on 2026-10-24: `web.fetch`, DeepSeek as a second engine of `web.search` (a connector may take any one of its keys), and Bluesky's search and posting, with settings that are not secrets, the account's handle and server, as part of a manifest. GitHub is still to come.

**Exit:** an agent calls `web.search` through the gateway; the broker answers with the key read from its store; `fella-server` never holds a store that can read; a run's grants are revoked when it ends; a person's session puts the key and an API key cannot.

## Not in this RFC

- Connectors written by others, run as WebAssembly with placeholders for keys, until it is decided to allow them.
- Signing in to a service on a person's behalf (OAuth): every built-in connector takes a key today.
- Model providers' keys, which agent-workspace's services read; they may move behind the broker later.

## Questions

Answered on 2026-10-24, each as recommended: the broker is its own program, a key is put only by a person's session, key names are per project, and web search through Brave is first.

1. **The broker as its own program**, `fella-broker` beside `fella-server`, or inside it? Recommended: its own program, so the server can never read a key whatever its flaws, and the Keychain allows one program.
2. **Who puts a key:** only a person's session, or also an API key with a scope such as `connectors:write`? Recommended: a person only, as decisions are; an application's key that leaks then cannot swap a key for one an attacker controls.
3. **Key names per project** (`<project id>-<name>`), or one set per server? Recommended: per project, since the server already holds several.
4. **The first connector:** web search through Brave? Recommended, as the demo app needs it.
