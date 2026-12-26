# The SDK

The SDK is a client for the API, available in TypeScript and in Python. Paths, bodies and answers are typed in both, so your editor completes them and a type checker catches a field that doesn't exist.

| | TypeScript | Python |
|---|---|---|
| Package | `@agentfellows/sdk` | `agentfellows` |
| Runs on | Node 24 or later, and browsers | Python 3.11 or later |
| A call | `fella.POST("/v1/runs", { body })`, by path | `fella.request_run(...)`, a method for each operation |
| Async | Every call is a promise | `AsyncClient` has the same methods as `Client`, each awaited |

The examples on this page come in both languages. Choose one above any example, and every page of the guide shows that language.

## Install the SDK

You can install the SDK from npm or PyPI:

```sh,ts
npm install @agentfellows/sdk
```

```sh,python
pip install agentfellows    # or: uv add agentfellows
```

If you work from a clone of the repository, use `pnpm add ../agentfellows/sdk` or `uv add ../agentfellows/sdk-python`.

## Find the page for a task

This table points to the page for each thing you are likely to want to do.

| Task | Where |
|---|---|
| Create an agent and give it settings | [Create an agent](agents.md#create-an-agent) |
| Start a run | [Start a run](agents.md#start-a-run) |
| Wait for a run to end and read its answer | [Wait for a run to end](agents.md#wait-for-a-run-to-end) |
| Show a run's progress on a page | [Show a run's progress](show-runs.md) |
| Let an agent show choices and plans, and hear the answer | [Show answers on a canvas](canvas.md) |
| Stop a run | [Stop a run](agents.md#stop-a-run) |
| Let a person approve or decline a tool call | [Approve or decline with a passkey](approvals.md#approve-or-decline-with-a-passkey) |
| Start an agent from an event or on a schedule | [Schedule and trigger runs](durable-runs.md) |
| Give an agent a tool of your application | [Give agents tools](tools.md) |
| Keep spend within a limit | [Set spending limits](budgets.md) |
| Read the audit trail | [Keep an audit trail](audit-log.md) |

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

`fella init` writes both settings to `app.env`. You can run your application with that file:

```sh,ts
node --env-file=PATH/app.env app.ts
```

```sh,python
uv run --env-file PATH/app.env app.py
```

For requests made on a person's behalf, use their session as the `key`. The other pages call that client `person`.

## Call an operation

In TypeScript a call names its path. In Python a call is the method named after the operation in the [API reference](api.md), such as `request_run` for `requestRun`:

```ts
const run = await orThrow(
  fella.POST("/v1/runs", { body: { agent_id: agentId, task: "Write the notes." } }),
);
const again = await orThrow(
  fella.GET("/v1/runs/{id}", { params: { path: { id: run.id } } }),
);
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

- A path parameter is positional, and query parameters and the body's fields are keyword arguments.
- An argument you leave out isn't sent, and `None` is JSON's `null`.
- A field whose name is a reserved word gains an underscore: `fella.move_file(from_="a.md", to="b.md")`.
- A body that isn't a record is passed as one argument: `fella.set_tier(0, body=None)`.

## List in pages

Lists of runs, approvals, notifications and audit events answer newest first, 50 at a time unless `limit` says otherwise, up to 200. Two of them also tell you where the next page starts: the audit trail, which goes back in time, and a run's events, which go forward, oldest first:

| Operation | Pass for the next page | The answer gives it as | On the last page |
|---|---|---|---|
| `GET /v1/audit` | `before` | `before` | `null` |
| `GET /v1/runs/{id}/events` | `after` | `next` | No events |

```ts
const events = [];
let before: number | undefined;
do {
  const page = await orThrow(
    fella.GET("/v1/audit", { params: { query: { before, limit: 200 } } }),
  );
  events.push(...page.events);
  before = page.before ?? undefined;
} while (before !== undefined);
```

```python
from agentfellows import OMIT

events = []
before = OMIT
while True:
    page = fella.list_audit(before=before, limit=200)
    events += page["events"]
    if page["before"] is None:
        break
    before = page["before"]
```

An argument given as `OMIT` isn't sent. Other lists, such as `GET /v1/runs`, answer only their first page, and you can narrow them with their filters, such as `agent_id`, `label` or `status`.

## Handle errors

When the server turns a request away, the SDK gives you an `ApiError` with the server's status, code and message. In TypeScript, `orThrow` returns the answer's data or throws the error. In Python, every method raises it:

```ts
import { ApiError } from "@agentfellows/sdk";

try {
  const id = crypto.randomUUID();
  await orThrow(fella.GET("/v1/runs/{id}", { params: { path: { id } } }));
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

The error also carries the request's id, as `requestId` in TypeScript and `request_id` in Python, so you can find the request in the server's log.

| Code | Status | What happened | Retry? |
|---|---|---|---|
| `invalid` | 400 | The request has a problem: a field, a value, or an idempotency key that was sent before with another request | No: change the request |
| `unauthenticated` | 401 | No key, or a key that is wrong, revoked or expired | No |
| `forbidden` | 403 | The key or the person isn't allowed to do this | No |
| `not_found` | 404 | No such record in this project | No |
| `conflict` | 409 | It already exists, or changed since you read it | After reading it again |
| `limit` | 429 | A connection's limit on calls is reached | Later |
| `too_many_requests` | 429 | The key sent too many requests | After a few seconds |
| `broker` | 502 | The credential broker couldn't make an outside call | Yes |
| `internal` | 500, 503 | The server failed, or a part of it is not running | Yes |

When the connection itself fails, you get the platform's own error: `TypeError` from `fetch`, or `httpx`'s.

## Retry safely

A request that failed with a 429, 500, 502 or 503, or whose connection failed, is worth retrying after a pause that grows each time. A request that creates something may have done its work before the failure. To make a retry safe, send the request with an idempotency key, the same one each time. The server then does the work once and answers each retry with the first answer.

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

A key is 1 to 255 characters and belongs to the project. Using the same key with a different request is turned away with `invalid`. Neither SDK retries on its own. In Python, you can hand in an `httpx.Client` of your own as `http_client=` to add retries.

## Check a webhook

The server signs what it sends to your application. Create the secret once with `POST /v1/webhook-secret`, then check each request's signature before you act on it:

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

The Python example is a [Starlette](https://www.starlette.io) handler, and `verify_webhook` accepts the header and the body from any framework.

## Use async in Python

`AsyncClient` has every method of `Client`:

```python
import asyncio
from agentfellows import AsyncClient

async def main() -> None:
    async with AsyncClient(base_url, key) as fella:
        project, members = await asyncio.gather(
            fella.get_project(), fella.list_members()
        )

asyncio.run(main())
```

## Call from other languages

Any language can call the [API](api.md) over HTTP. [`examples/durable-runs`](https://github.com/agentfellows/agentfellows/tree/main/examples/durable-runs) has samples in Rust and curl.

The other pages of this guide show their examples in both languages too, and each Python call is the method named after its operation.

## Next steps

- Build a first application step by step with the [tutorial](tutorial.md).
- See how your application and the server share the work in [Your application](your-application.md).
- Look up every operation in the [API reference](api.md).
