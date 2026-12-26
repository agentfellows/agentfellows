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

Install it from npm with `npm install @agentfellows/sdk`, or from a clone with `pnpm add ../sdk`. It runs on Node 24 or later, or in a browser, and its only dependency is [`openapi-fetch`](https://openapi-ts.dev/openapi-fetch/).

The [guide's SDK page](../docs/guide/src/sdk.md) shows each task in both languages.

## The client

- **`createClient({ baseUrl, key })`** gives you every operation, typed by its path, method, body and answer, so your editor can complete them and the type checker flags a field that doesn't exist.
- **The key** is either an application's API key (`af_...`) or a person's session (`fs_...`).
- **`Schemas["Run"]`** and the rest are the names of the API's records.

## Calls

| What | How it's passed | Example |
|---|---|---|
| A path parameter | `params.path` | `fella.GET("/v1/runs/{id}", { params: { path: { id } } })` |
| A query parameter | `params.query` | `fella.GET("/v1/runs", { params: { query: { status: "running", limit: 50 } } })` |
| The JSON body | `body` | `fella.POST("/v1/runs", { body: { agent_id, task } })` |
| A header | `headers` | `fella.POST("/v1/runs", { body, headers: idempotent(key) })` |

## Answers and errors

- **`orThrow(request)`** returns the answer's data, typed by the operation.
- **A refused request throws `ApiError`,** which carries the HTTP `status`, the server's `code`, its `message` and the `requestId`, so you can find the request in the server's log:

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

**`idempotencyKey()` and `idempotent(key)`** make a retry safe. Send the same key with each retry of a request that creates something, and the server does the work once, answering each retry with the first answer:

```ts
import { idempotencyKey, idempotent } from "@agentfellows/sdk";

const key = idempotencyKey();
await orThrow(fella.POST("/v1/runs", { body, headers: idempotent(key) }));
```

The client doesn't retry on its own.

## Answers on a canvas

An agent with `canvas` turned on can show a decision, a plan or a table, and a person answers on your page. Your backend reads the canvases and puts the person's choice back. The page never holds a key, and the key that answers needs only the scope `runs:answer`. The guide page [Show answers on a canvas](../docs/guide/src/canvas.md) tells the whole story.

```ts
// Everything the run showed, each canvas with the answers given so far.
const { canvases } = await orThrow(
  fella.GET("/v1/runs/{id}/canvases", { params: { path: { id: runId } } }),
);
// canvases[0].messages goes to <agent-canvas>, and canvases[0].text is Markdown for anything else.

// The person chose. `choice` is what the canvas's own `canvas-action` event carries.
const kept = await orThrow(
  fella.PUT("/v1/runs/{id}/canvases/{n}/answers/{block}", {
    params: { path: { id: runId, n: 1, block: "decision_1" } },
    body: { choice: "pg", note: "Only if we can export later." },
    headers: idempotent(idempotencyKey()),
  }),
);
console.log(kept.status, kept.woken); // "answered", and whether the agent was woken now
```

`GET /v1/runs/{id}/canvases/{n}` reads one canvas. Sending the same answer again is safe: it answers `already: true` and wakes the agent once. A different answer to a question that was answered is refused with `409` and the code `already_answered`.

The AG-UI stream of `GET /v1/runs/{id}/ag-ui` carries each canvas as a `CUSTOM` event named `canvas`, and each answer as one named `canvas_answer`. The API description leaves their values open, so type them yourself:

```ts
type CanvasEvent = {
  type: "CUSTOM";
  name: "canvas";
  value: {
    id: string; n: number; surfaceId: string; catalogId: string;
    messages: object[]; text: string; fallback: boolean; outside: boolean;
    answers: Record<string, { choice: string | null; declined?: boolean; note?: string }>;
  };
};
type CanvasAnswerEvent = {
  type: "CUSTOM";
  name: "canvas_answer";
  value: { id: string; n: number; block: string; answer: { choice: string | null; declined?: boolean; note?: string } };
};
```

## Webhook calls

The server signs each call it makes to one of your webhook tools, and each batch of events it delivers, with the project's webhook secret, in the `Fella-Signature` header. Please check it with **`verifyWebhook(secret, header, body)`** before acting on the call, passing the body exactly as it arrived:

```ts
import { SIGNATURE_HEADER, verifyWebhook } from "@agentfellows/sdk";

const body = await request.text();
if (!(await verifyWebhook(SECRET, request.headers.get(SIGNATURE_HEADER), body))) {
  return new Response(null, { status: 401 });
}
```

A signature older than five minutes isn't accepted. `signWebhook(secret, body)` signs a body as the server does, for your own tests.

## Passkeys

**`@agentfellows/sdk/passkeys`** is the browser's half of a person's passkey. `createPasskey(options)` and `usePasskey(options)` take the options a `/start` step answers and return what its `/finish` step takes, for registering, signing in and deciding an approval. It has no imports, so a page can load it once its types are stripped.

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

The tests use the control plane's Postgres (`docker compose up -d --wait` in `control-plane/`), or `AGENTFELLOWS_CONTROL_PLANE_TEST_DATABASE_URL`. Whenever `openapi.json` changes, regenerate the types.
