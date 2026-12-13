# @agentfellows/sdk

A typed client for [`fella-server`](../control-plane/server/)'s `/v1` API, for applications in TypeScript ([RFC 0003](../control-plane/docs/rfcs/0003-the-typescript-sdk-and-the-demo-app.md)). Its types are generated from the server's OpenAPI description, so they cannot drift from it; a few helpers an application needs beside them are written by hand.

**Status:** built and tested against a running server. Node 24 or later, or any browser.

**Install** from the [release](https://github.com/agentfellows/agentfellows/releases/latest): `npm install ./agentfellows-sdk-0.1.0.tgz`. Not on npm yet.

```ts
import { readFileSync } from "node:fs";
import { createClient, orThrow } from "@agentfellows/sdk";

// app.env, written by `fella init`, names the server and the file holding the key
const key = readFileSync(process.env.FELLA_KEY_FILE!, "utf8").trim();
const fella = createClient({ baseUrl: process.env.FELLA_URL!, key });
const project = await orThrow(fella.GET("/v1/project"));
const run = await orThrow(
  fella.POST("/v1/runs", { body: { agent_id: agentId, task: "Write a post about Rust 2.0." } }),
);
```

- **`createClient({ baseUrl, key })`:** every operation, typed by its path, method, body and answer, on [`openapi-fetch`](https://openapi-ts.dev/openapi-fetch/). `key` is an application's API key (`af_...`) or a person's session (`fs_...`). `Schemas["Run"]` and the rest name the API's records.
- **`orThrow(request)`:** the answer's data, or an `ApiError` with the HTTP status, the server's `code` and the `X-Request-Id` to find it in the server's log.
- **`idempotencyKey()` and `idempotent(key)`:** send the same key with a retried create, and the server does the work once: `fella.POST("/v1/runs", { body, headers: idempotent(key) })`.
- **`verifyWebhook(secret, header, body)`:** check a webhook tool call's `Fella-Signature` before acting on it, with the body exactly as it arrived. `signWebhook` makes one, for an application's own tests.
- **`@agentfellows/sdk/passkeys`:** the browser's half of a person's passkey. `createPasskey(options)` and `usePasskey(options)` take the options a `/start` step answers and give what its `/finish` takes, for registering, signing in and deciding a proposal. It has no imports, so a page can load it once its types are stripped.

## Developing

```sh
pnpm install
pnpm generate      # src/schema.ts from ../control-plane/server/openapi.json
pnpm check:schema  # fails when src/schema.ts differs from it
pnpm lint && pnpm typecheck
pnpm test          # builds fella-server and tests against it, on Postgres at :5439
```

The tests need the control plane's Postgres (`docker compose up -d --wait` in `control-plane/`), or `AGENTFELLOWS_CONTROL_PLANE_TEST_DATABASE_URL`. Regenerate the types whenever `openapi.json` changes.
