# @agentfellows/sdk

A typed TypeScript client for [`fella-server`](../control-plane/server/)'s `/v1` API, its types generated from the server's OpenAPI description ([RFC 0003](../control-plane/docs/rfcs/0003-the-typescript-sdk-and-the-demo-app.md)). The Python one is [`agentfellows`](../sdk-python/).

```ts
import { readFileSync } from "node:fs";
import { createClient, orThrow } from "@agentfellows/sdk";

// app.env, written by `fella init`, names the server and the file holding the key
const key = readFileSync(process.env.FELLA_KEY_FILE!, "utf8").trim();
const fella = createClient({ baseUrl: process.env.FELLA_URL!, key });

const writer = await orThrow(fella.POST("/v1/members", { body: { kind: "agent", name: "Release notes" } }));
const run = await orThrow(
  fella.POST("/v1/runs", { body: { agent_id: writer.id, task: "Announce release v2.4", labels: ["release:v2.4"] } }),
);
const { runs } = await orThrow(fella.GET("/v1/runs", { params: { query: { status: "running" } } }));
```

Install it from the [release](https://github.com/agentfellows/agentfellows/releases/latest): `npm install ./agentfellows-sdk-0.4.0.tgz`. Not on npm yet. From a clone: `pnpm add ../sdk`. It needs Node 24 or later, or a browser, and its only dependency is [`openapi-fetch`](https://openapi-ts.dev/openapi-fetch/).

The [guide's SDK page](../docs/guide/src/sdk.md) shows each task in both languages.

## The client

- **`createClient({ baseUrl, key })`** gives every operation, typed by its path, method, body and answer, so an editor completes them and the type checker refuses a field that does not exist.
- **The key** is an application's API key (`af_...`) or a person's session (`fs_...`).
- **`Schemas["Run"]`** and the rest name the API's records.

## Calls

| What | How it is passed | Example |
|---|---|---|
| A path parameter | `params.path` | `fella.GET("/v1/runs/{id}", { params: { path: { id } } })` |
| A query parameter | `params.query` | `fella.GET("/v1/runs", { params: { query: { status: "running", limit: 50 } } })` |
| The JSON body | `body` | `fella.POST("/v1/runs", { body: { agent_id, task } })` |
| A header | `headers` | `fella.POST("/v1/runs", { body, headers: idempotent(key) })` |

## Answers and errors

- **`orThrow(request)`** gives the answer's data, typed by the operation.
- **A refusal throws `ApiError`,** with the HTTP `status`, the server's `code`, its `message` and the `requestId` to find it in the server's log:

  ```ts
  import { ApiError } from "@agentfellows/sdk";

  try {
    await orThrow(fella.GET("/v1/runs/{id}", { params: { path: { id: runId } } }));
  } catch (e) {
    if (e instanceof ApiError) console.log(e.status, e.code, e.message, e.requestId); // 404 not_found ...
  }
  ```

  `code` is the server's: `invalid`, `unauthenticated`, `forbidden`, `not_found`, `conflict`, `limit`, `too_many_requests`, `broker` or `internal`. A connection that fails throws `fetch`'s own error.

## Retries

**`idempotencyKey()` and `idempotent(key)`:** send the same key with each retry of a request that creates something, and the server does the work once, answering each retry with the first answer:

```ts
import { idempotencyKey, idempotent } from "@agentfellows/sdk";

const key = idempotencyKey();
await orThrow(fella.POST("/v1/runs", { body, headers: idempotent(key) }));
```

The client does not retry on its own.

## Webhook calls

The server signs each call it makes to one of your webhook tools, and each batch of events it delivers, with the project's webhook secret, in the `Fella-Signature` header. Check it with **`verifyWebhook(secret, header, body)`** before acting on the call, with the body exactly as it arrived:

```ts
import { SIGNATURE_HEADER, verifyWebhook } from "@agentfellows/sdk";

const body = await request.text();
if (!(await verifyWebhook(SECRET, request.headers.get(SIGNATURE_HEADER), body))) {
  return new Response(null, { status: 401 });
}
```

A signature older than five minutes is refused. `signWebhook(secret, body)` signs a body as the server does, for your own tests.

## Passkeys

**`@agentfellows/sdk/passkeys`** is the browser's half of a person's passkey. `createPasskey(options)` and `usePasskey(options)` take the options a `/start` step answers and give what its `/finish` takes, for registering, signing in and deciding an approval. It has no imports, so a page can load it once its types are stripped.

## Working on it

```sh
pnpm install
pnpm generate      # src/schema.ts from ../control-plane/server/openapi.json
pnpm check:schema  # fails when src/schema.ts differs from it
pnpm lint && pnpm typecheck
pnpm test          # builds fella-server and tests against it, on Postgres at :5439
pnpm check:package # packs it as published, then installs and runs it in an empty project
```

The repository's examples and tests use the TypeScript source in `src/`. The published package holds JavaScript and declarations, built to `dist/` by `pnpm build`, which `pnpm pack` runs first.

The tests need the control plane's Postgres (`docker compose up -d --wait` in `control-plane/`), or `AGENTFELLOWS_CONTROL_PLANE_TEST_DATABASE_URL`. Regenerate the types whenever `openapi.json` changes.
