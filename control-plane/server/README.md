# fella-server

An agent system's runtime behind one HTTP API at `/v1`, for any application: [RFC 0001](../docs/rfcs/0001-server-and-api.md).

**Status:** steps 1 to 3 of RFC 0001 are built: the project, the application's API keys with their scopes, people who sign in with passkeys, the organisation, agents' settings, and the project's audit chain. The API will change before v0.1.0, and it is not published.

## Running it

```sh
export FELLA_DATABASE_URL=postgres://user:password@127.0.0.1:5432/fella
fella-server migrate          # install the schema, as the database's owner
fella-server init "My desk"   # make the project and its first key, shown once
fella-server serve            # answer /v1 on 127.0.0.1:7080
```

- `FELLA_OWNER_DATABASE_URL`: the role that owns the database, for `migrate`, when the server runs as another role. With `FELLA_APP_ROLE`, `migrate` grants that role what the server needs: it reads, adds and revokes, and never deletes or rewrites the audit chain.
- `FELLA_LISTEN`: the address to answer on, `127.0.0.1:7080` by default.
- `FELLA_ORIGIN`: where people's pages are served, `http://localhost:7080` by default. A passkey belongs to this origin's host name, and browsers refuse passkeys on a bare IP address.
- `FELLA_TOOLS_URL`: the tool gateway's address as agent-workspace reaches it, `/v1/tools/mcp` at the origin by default.

## The API

[`openapi.json`](openapi.json) describes every route, and is served at `/v1/openapi.json`. CI checks it with Redocly's strict rules, and a test calls every operation it lists against a running server.

```sh
curl -H "Authorization: Bearer $AF_KEY" http://127.0.0.1:7080/v1/project
curl -H "Authorization: Bearer $AF_KEY" http://127.0.0.1:7080/v1/audit/verify
```

- **Keys:** `af_` and 64 hex digits, sent as `Authorization: Bearer`. Only a hash is kept; a key is shown once, when it is made. Each carries scopes (`project:read`, `keys:read`, `keys:write`, `audit:read` and those below), and a key can only give a new key scopes it holds itself.
- **People:** a key with `people:write` invites a person (`POST /v1/people`), and gets a one-time invite, `fi_...`, valid for 24 hours and never shown again. With it the person registers a passkey (`/v1/passkeys/register/start` and `/finish`, the browser's `navigator.credentials.create` between them) and is signed in. Later they sign in with the passkey (`/v1/passkeys/sign-in/start` and `/finish`). A session, `fs_...`, lasts 12 hours, is sent as `Bearer` like a key, may do everything in its project, and ends at once with `POST /v1/sign-out`. Invites and sessions are kept only as hashes; a passkey is kept as its public key and counter. A ceremony's state is kept in memory for five minutes between its steps.
- **The organisation:** `/v1/grades`, `/v1/roles`, `/v1/groups` and `/v1/members`, each listed, made with `POST` and replaced with `PUT /{id}`, with the scopes `org:read` and `org:write`. Every change checks the rules over the whole tree and is refused with every problem it would cause.
- **Agents:** `/v1/tools` (the catalog), `/v1/profiles`, `/v1/tiers` and `PUT /v1/tiers/{tier}`, and for an agent member `GET /v1/agents/{id}`, `PUT /v1/agents/{id}/settings` (a new revision, checked against the catalog, the project and the agent's grade), `GET /v1/agents/{id}/revisions` and `POST /v1/agents/{id}/restore`, with `agents:read` and `agents:write`.
- **Runs:** `POST /v1/runs` asks for one (`runs:start`), answered with the run queued or refused with the first hold's sentence. Beside the API, a worker starts each queued run's session in agent-workspace (the provider profile's key read from the variable it names), follows it every second, records every model reply in the ledger, and ends the run with its outcome, answer and exact cost; restarted, it carries on where it stopped; `GET /v1/runs`, `GET /v1/runs/{id}` (`runs:read`); `POST /v1/runs/{id}/stop` (`runs:stop`). **Holds:** `GET /v1/holds`, `POST /v1/holds`, `DELETE /v1/holds/{id}` (`holds:read`, `holds:write`); `stop_all` is the kill switch.
- **Tools:** an agent calls its tools at `POST /v1/tools/mcp`, a stateless MCP server that takes only a running run's calls, with its token and session as agent-workspace adds them. Each call is checked against the agent's tools, the tool's `input_schema` and the guardrail policy (`GET` and `PUT /v1/policy`, `policy:read`, `policy:write`), whose breaker ends the run as `breaker`. A webhook tool (`kind: webhook`, with its `url`) is posted the call, signed: `POST /v1/webhook-secret` (`keys:write`) makes the secret, shown once, and each call carries `Fella-Signature: t=<unix seconds>,v1=<hex HMAC-SHA256 of the seconds, a full stop and the body>`; check it, and that it is under five minutes old, before acting. Every call is in the audit chain as `tool.called` by the agent.
- **Proposals:** a call of a tool with `needs_approval` waits as a proposal (`GET /v1/proposals`, `GET /v1/proposals/{id}`, `proposals:read`), and the agent is told so. Only a person's passkey decides it: `POST /v1/proposals/{id}/decide/start` with the person and `approve` or `decline` gives the browser's options for that one decision, and `/decide/finish` takes the passkey's answer. An application's key may relay both from its own page, but never decides alone; the decision is recorded as the person's. An approved webhook tool is then posted the call, with `proposal_id` and `approved_by`, and its answer is kept. A proposal not decided within the tool's `approval_hours` (48 by default) expires.
- **Errors:** `{"error": {"code": "...", "message": "..."}}`, the code one of `invalid`, `unauthenticated`, `forbidden`, `not_found`, `conflict`, `internal`.
- **The audit chain:** every change is recorded as the key that made it (`"actor": {"kind": "key", "id": ...}`); `GET /v1/audit` pages it newest first, `GET /v1/audit/verify` recomputes it.
- **Idempotency keys:** a creating request may send `Idempotency-Key: <any string>`. The same key with the same request is answered with the first answer, without the work done twice, even when the retries arrive together; the same key with another request is refused. The key is kept in the transaction that did the work. Making a key and inviting a person take none: their answers hold a secret shown once, which is never kept.
- **Counters:** `GET /v1/metrics`, in Prometheus' text format: requests, refusals (4xx), failures (5xx) and replays since the server started.
- **Request ids:** every answer carries `X-Request-Id`, the client's own when it is up to 64 letters, digits, `-` and `_`, otherwise a new `req_...`; every request is one JSON line on standard output with it, its method, path, status and time.
- **A wrong database setting stops it:** the server connects with `search_path=agent_runtime` and refuses to start unless its audit table is `agent_runtime.audit_events`.
- **Compatibility:** `/v1` only gains fields and endpoints.

## Developing

The tests need the control plane's Postgres: `docker compose up -d --wait` in `control-plane/`, then `cargo test -p agentfellows-server`.
