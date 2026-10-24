# fella-server

An agent system's runtime behind one HTTP API at `/v1`, for any application: [RFC 0001](../docs/rfcs/0001-server-and-api.md).

**Status:** step 1 of RFC 0001 is being built. Today the server holds the project, the application's API keys with their scopes, and the project's audit chain; people with passkeys come next. The API will change before v0.1.0, and it is not published.

## Running it

```sh
export FELLA_DATABASE_URL=postgres://user:password@127.0.0.1:5432/fella
fella-server migrate          # install the schema, as the database's owner
fella-server init "My desk"   # make the project and its first key, shown once
fella-server serve            # answer /v1 on 127.0.0.1:7080
```

- `FELLA_OWNER_DATABASE_URL`: the role that owns the database, for `migrate`, when the server runs as another role. With `FELLA_APP_ROLE`, `migrate` grants that role what the server needs: it reads, adds and revokes, and never deletes or rewrites the audit chain.
- `FELLA_LISTEN`: the address to answer on, `127.0.0.1:7080` by default.

## The API

[`openapi.json`](openapi.json) describes every route, and is served at `/v1/openapi.json`. CI checks it with Redocly's strict rules, and a test calls every operation it lists against a running server.

```sh
curl -H "Authorization: Bearer $AF_KEY" http://127.0.0.1:7080/v1/project
curl -H "Authorization: Bearer $AF_KEY" http://127.0.0.1:7080/v1/audit/verify
```

- **Keys:** `af_` and 64 hex digits, sent as `Authorization: Bearer`. Only a hash is kept; a key is shown once, when it is made. Each carries scopes (`project:read`, `keys:read`, `keys:write`, `audit:read`), and a key can only give a new key scopes it holds itself.
- **Errors:** `{"error": {"code": "...", "message": "..."}}`, the code one of `invalid`, `unauthenticated`, `forbidden`, `not_found`, `conflict`, `internal`.
- **The audit chain:** every change is recorded as the key that made it (`"actor": {"kind": "key", "id": ...}`); `GET /v1/audit` pages it newest first, `GET /v1/audit/verify` recomputes it.
- **Request ids:** every answer carries `X-Request-Id`, the client's own when it is up to 64 letters, digits, `-` and `_`, otherwise a new `req_...`; every request is one JSON line on standard output with it, its method, path, status and time.
- **A wrong database setting stops it:** the server connects with `search_path=agent_runtime` and refuses to start unless its audit table is `agent_runtime.audit_events`.
- **Compatibility:** `/v1` only gains fields and endpoints.

## Developing

The tests need the control plane's Postgres: `docker compose up -d --wait` in `control-plane/`, then `cargo test -p agentfellows-server`.
