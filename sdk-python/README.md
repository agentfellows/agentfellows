# agentfellows

A typed Python client for `fella-server`'s `/v1` API, generated from its OpenAPI description ([RFC 0063](../control-plane/docs/rfcs/0063-the-python-sdk.md)). The TypeScript one is [`@agentfellows/sdk`](../sdk/).

```python
import os
from pathlib import Path
from agentfellows import Client

# app.env, written by `fella init`, names the server and the file holding the key
key = Path(os.environ["FELLA_KEY_FILE"]).read_text().strip()
af = Client(base_url=os.environ["FELLA_URL"], key=key)

writer = af.add_member(kind="agent", name="Release notes")
run = af.request_run(agent_id=writer["id"], task="Announce release v2.4", labels=["release:v2.4"])
for r in af.list_runs(status="running")["runs"]:
    print(r["task"], r["cost_usd"])
```

Install it from the [release](https://github.com/agentfellows/agentfellows/releases/latest): `pip install ./agentfellows-0.1.0-py3-none-any.whl`, or `uv add ./agentfellows-0.1.0-py3-none-any.whl`. Not on PyPI yet. From a clone: `uv add ../sdk-python`. It needs Python 3.11 or later, and its only dependency is `httpx`.

The [guide's SDK page](../docs/guide/src/sdk.md) shows each task in both languages.

## The client

- **A method for each operation an application calls,** 228 of them, named after the operation in the [API reference](../docs/guide/src/api.md): `requestRun` is `request_run`.
- **`Client` and `AsyncClient`** have the same methods. `AsyncClient`'s are awaited:

  ```python
  async with AsyncClient(base_url, key) as af:
      project, members = await asyncio.gather(af.get_project(), af.list_members())
  ```

- **The key** is an application's API key (`af_...`) or a person's session (`fs_...`). A few operations take none, such as `health` and a person's sign-in steps: `Client(base_url)` calls those.
- **An `httpx.Client` of your own** can be handed in as `http_client=`, for a proxy, retries or tests. The default timeout is 30 seconds, set with `timeout=`.

## Calls

| What | How it is passed | Example |
|---|---|---|
| A path parameter | Positional | `af.get_run(run_id)` |
| A query parameter | Keyword | `af.list_runs(status="running", limit=50)` |
| A field of the JSON body | Keyword | `af.request_run(agent_id=..., task=...)` |
| A body that is not a record, or has a field named like a path parameter | `body=` | `af.set_tier(0, body=None)` |
| A file | `content=`, bytes or a binary file, and its media type as `content_type=` when you know it | `af.upload_file(folder="in", name="a.pdf", content=data, content_type="application/pdf")` |

- **An argument you leave out is not sent.** `None` is JSON's `null`: `af.add_member(kind="agent", name="Ben", group_id=None)` sends `"group_id": null`.
- **A field named by a Python reserved word gains an underscore:** `af.move_file(from_="a.md", to="b.md")` sends `from`.

## Answers and errors

- **An answer** is the server's JSON as a `dict`, typed as a `TypedDict` from `agentfellows.types`, so an editor completes its fields and a type checker refuses one that does not exist. Nothing is checked at run time. An answer with no body is `None`; `get_run_output` and `metrics` answer text.
- **A refusal raises `ApiError`:**

  ```python
  from agentfellows import ApiError

  try:
      af.get_run(run_id)
  except ApiError as e:
      print(e.status, e.code, e.message, e.request_id)  # 404 not_found ...
  ```

  `code` is the server's: `invalid`, `unauthenticated`, `forbidden`, `not_found`, `conflict`, `limit`, `too_many_requests`, `broker` or `internal`. A connection that fails raises `httpx`'s own error.

## Retries

**`idempotency_key=`** is taken by the operations that create something, such as `request_run`. Send the same key with each retry, and the server does the work once, answering each retry with the first answer:

```python
from agentfellows import idempotency_key

key = idempotency_key()
af.request_run(agent_id=writer["id"], task="Announce release v2.4", idempotency_key=key)
```

The client does not retry on its own; an `httpx.Client` of your own, handed in as `http_client=`, can.

## Webhook calls

The server signs each call it makes to one of your webhook tools, and each batch of events it delivers, with the project's webhook secret, in the `Fella-Signature` header. Check it before acting on the call, with the body exactly as it arrived:

```python
from agentfellows import SIGNATURE_HEADER, verify_webhook


async def publish(request):  # a Starlette handler
    body = await request.body()
    if not verify_webhook(SECRET, request.headers.get(SIGNATURE_HEADER), body):
        return Response(status_code=401)
    return publish_post(json.loads(body))
```

A signature older than five minutes is refused. `sign_webhook(secret, body)` signs a body as the server does, for your own tests.

## Working on it

```sh
uv sync
uv run scripts/generate.py           # after openapi.json changes
uv run scripts/generate.py --check   # what CI runs
uv run ruff check . && uv run ruff format --check .
uv run pyright
uv run pytest                        # builds fella-server and tests against it
```

The tests need Postgres, at `AGENTFELLOWS_CONTROL_PLANE_TEST_DATABASE_URL` or `postgres://postgres:postgres@127.0.0.1:5439/postgres`. Each run makes a database of its own.

| File | What it is |
|---|---|
| `scripts/generate.py` | Writes the two generated files from `control-plane/server/openapi.json` |
| `src/agentfellows/_client.py` | Generated: `Client` and `AsyncClient` |
| `src/agentfellows/types.py` | Generated: a `TypedDict` for each record |
| `src/agentfellows/_base.py` | By hand: how a request is built and an answer read, `ApiError`, `OMIT` |
| `src/agentfellows/webhook.py` | By hand: `verify_webhook` and `sign_webhook` |
| `wrong/` | A file `pyright` must refuse, checked by a test |
