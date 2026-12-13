# The SDK

The SDK is a client for the API, in TypeScript and in Python. Paths, bodies and answers are typed in both, so an editor completes them and a type checker refuses a field that does not exist.

| | TypeScript | Python |
|---|---|---|
| Package | `@agentfellows/sdk` | `agentfellows` |
| Runs on | Node 24 or later, and browsers | Python 3.11 or later |
| A call | `fella.POST("/v1/runs", { body })`, by path | `fella.request_run(...)`, a method for each operation |
| Async | Every call is a promise | `AsyncClient` has the same methods as `Client`, each awaited |

The examples on this page are in both languages. Choose one above any example, and every page shows it.

Install it from the [release](https://github.com/agentfellows/agentfellows/releases/latest). Neither is on npm or PyPI yet.

```sh,ts
npm install ./agentfellows-sdk-0.1.0.tgz
```

```sh,python
pip install ./agentfellows-0.1.0-py3-none-any.whl    # or: uv add ./agentfellows-0.1.0-py3-none-any.whl
```

From a clone of the repository, `pnpm add ../agentfellows/sdk` or `uv add ../agentfellows/sdk-python`.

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

```python
import os
from pathlib import Path
from agentfellows import Client

fella = Client(
    base_url=os.environ["FELLA_URL"],
    key=Path(os.environ["FELLA_KEY_FILE"]).read_text().strip(),
)
project = fella.get_project()
```

`fella init` writes both settings to `app.env`. Run your application with it:

```sh,ts
node --env-file=PATH/app.env app.ts
```

```sh,python
uv run --env-file PATH/app.env app.py
```

For requests a person makes, use their session as the `key`. The other pages call that client `person`.

## Call an operation

In TypeScript a call names its path. In Python it is the method named after the operation in the [API reference](api.md), such as `request_run` for `requestRun`:

```ts
const run = await orThrow(
  fella.POST("/v1/runs", { body: { agent_id: agentId, task: "Write the notes." } }),
);
const again = await orThrow(fella.GET("/v1/runs/{id}", { params: { path: { id: run.id } } }));
const { runs } = await orThrow(
  fella.GET("/v1/runs", { params: { query: { status: "running", limit: 50 } } }),
);
```

```python
run = fella.request_run(agent_id=agent_id, task="Write the notes.")
again = fella.get_run(run["id"])
runs = fella.list_runs(status="running", limit=50)["runs"]
```

In Python:

- A path parameter is positional. Query parameters and the body's fields are keyword arguments.
- An argument you leave out is not sent. `None` is JSON's `null`.
- A field named by a reserved word gains an underscore: `fella.move_file(from_="a.md", to="b.md")`.
- A body that is not a record is one argument: `fella.set_tier(0, body=None)`.

## Handle errors

A refusal is an `ApiError`, with the server's status, code and message. In TypeScript `orThrow` gives the answer's data or throws it; in Python every method raises it:

```ts
import { ApiError } from "@agentfellows/sdk";

try {
  await orThrow(fella.GET("/v1/runs/{id}", { params: { path: { id: crypto.randomUUID() } } }));
} catch (error) {
  if (!(error instanceof ApiError)) throw error;
  console.log(error.status, error.code, error.message);
}
```

```python
import uuid
from agentfellows import ApiError

try:
    fella.get_run(str(uuid.uuid4()))
except ApiError as error:
    print(error.status, error.code, error.message)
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

```python
from agentfellows import idempotency_key

key = idempotency_key()
fella.request_run(agent_id=agent_id, task="Write the notes.", idempotency_key=key)
fella.request_run(agent_id=agent_id, task="Write the notes.", idempotency_key=key)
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

```python
import json
from agentfellows import SIGNATURE_HEADER, verify_webhook
from starlette.requests import Request
from starlette.responses import JSONResponse, Response

async def receive(request: Request) -> Response:
    body = await request.body()
    signature = request.headers.get(SIGNATURE_HEADER)
    if not verify_webhook(webhook_secret, signature, body):
        return Response("Wrong signature", status_code=401)
    call = json.loads(body)
    return JSONResponse({"published": call["arguments"]["text"]})
```

The Python example is a [Starlette](https://www.starlette.io) handler. `verify_webhook` takes the header and the body from any framework.

## Async in Python

`AsyncClient` has every method of `Client`:

```python
import asyncio
from agentfellows import AsyncClient

async def main() -> None:
    async with AsyncClient(base_url, key) as fella:
        project, members = await asyncio.gather(fella.get_project(), fella.list_members())

asyncio.run(main())
```

## Other languages

Any language can call the [API](api.md) over HTTP. [`examples/durable-runs`](https://github.com/agentfellows/agentfellows/tree/main/examples/durable-runs) has samples in Rust and curl.

The other pages of this guide show their examples in both languages too. Each Python call is the method named after its operation.
