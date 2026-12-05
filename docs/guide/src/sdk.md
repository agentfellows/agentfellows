# The SDK

`@agentfellows/sdk` is a TypeScript client for the API. Every path, body and answer is typed. It runs on Node 24 or later and in browsers.

Until the first release, link it from a checkout:

```json
{ "dependencies": { "@agentfellows/sdk": "link:../agentfellows/sdk" } }
```

## Make a client

```ts
import { readFileSync } from "node:fs";
import { createClient, orThrow } from "@agentfellows/sdk";

const fella = createClient({
  baseUrl: process.env.FELLA_URL!,
  key: readFileSync(process.env.FELLA_KEY_FILE!, "utf8").trim(),
});
const project = await orThrow(fella.GET("/v1/project"));
```

`fella init` writes both settings to `app.env`. Run your application with `node --env-file=PATH/app.env`.

For requests a person makes, use their session as the `key`. The other pages call that client `person`.

## Handle errors

`orThrow` gives the answer's data, or throws an `ApiError`:

```ts
import { ApiError } from "@agentfellows/sdk";

try {
  await orThrow(fella.GET("/v1/runs/{id}", { params: { path: { id: crypto.randomUUID() } } }));
} catch (error) {
  if (!(error instanceof ApiError)) throw error;
  console.log(error.status, error.code, error.message);
}
```

## Retry safely

Send the same key with a repeated request, and the server does the work once:

```ts
import { idempotencyKey, idempotent } from "@agentfellows/sdk";

const key = idempotencyKey();
const body = { agent_id: agentId, task: "Write the notes." };
await orThrow(fella.POST("/v1/runs", { body, headers: idempotent(key) }));
await orThrow(fella.POST("/v1/runs", { body, headers: idempotent(key) }));
```

## Check a webhook

The server signs what it sends to your application. Make the secret once, with `POST /v1/webhook-secret`, and check each request before you act on it:

```ts
import { SIGNATURE_HEADER, verifyWebhook } from "@agentfellows/sdk";

async function receive(request: Request): Promise<Response> {
  const body = await request.text();
  const signature = request.headers.get(SIGNATURE_HEADER) ?? "";
  if (!(await verifyWebhook(webhookSecret, signature, body))) {
    return new Response("Wrong signature", { status: 401 });
  }
  const call = JSON.parse(body);
  return Response.json({ published: call.arguments.text });
}
```

## Other languages

Any language can call the [API](api.md) over HTTP. [`examples/durable-runs`](https://github.com/agentfellows/agentfellows/tree/main/examples/durable-runs) has samples in Rust and curl.
