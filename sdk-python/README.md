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

Install it from PyPI with `pip install agentfellows` or `uv add agentfellows`, or from a clone with `uv add ../sdk-python`. It runs on Python 3.11 or later, and its only dependency is `httpx`.

The [guide's SDK page](../docs/guide/src/sdk.md) shows each task in both languages.

## The client

- **A method for each operation an application calls,** 228 of them, named after the operation in the [API reference](../docs/guide/src/api.md): `requestRun` becomes `request_run`.
- **`Client` and `AsyncClient`** have the same methods, and `AsyncClient`'s are awaited:

  ```python
  async with AsyncClient(base_url, key) as af:
      project, members = await asyncio.gather(af.get_project(), af.list_members())
  ```

- **The key** is an application's API key (`af_...`) or a person's session (`fs_...`). A few operations, such as `health` and a person's sign-in steps, take no key, and `Client(base_url)` calls those.
- **An `httpx.Client` of your own** can be passed in as `http_client=`, for a proxy, retries or tests. The default timeout is 30 seconds, and `timeout=` changes it.

## Calls

| What | How it's passed | Example |
|---|---|---|
| A path parameter | Positional | `af.get_run(run_id)` |
| A query parameter | Keyword | `af.list_runs(status="running", limit=50)` |
| A field of the JSON body | Keyword | `af.request_run(agent_id=..., task=...)` |
| A body that is not a record, or has a field named like a path parameter | `body=` | `af.set_tier(0, body=None)` |
| A file | `content=`, bytes or a binary file, and its media type as `content_type=` when you know it | `af.upload_file(folder="in", name="a.pdf", content=data, content_type="application/pdf")` |

- **An argument you leave out isn't sent.** `None` is JSON's `null`: `af.add_member(kind="agent", name="Ben", group_id=None)` sends `"group_id": null`.
- **A field named like a Python reserved word gets an underscore:** `af.move_file(from_="a.md", to="b.md")` sends `from`.

## Answers and errors

- **An answer** is the server's JSON as a `dict`, typed as a `TypedDict` from `agentfellows.types`, so your editor can complete its fields and a type checker flags one that doesn't exist. Nothing is checked at run time. An answer with no body is `None`, and `get_run_output` and `metrics` answer with text.
- **A refused request raises `ApiError`:**

  ```python
  from agentfellows import ApiError

  try:
      af.get_run(run_id)
  except ApiError as e:
      print(e.status, e.code, e.message, e.request_id)  # 404 not_found ...
  ```

  `code` is the server's: `invalid`, `unauthenticated`, `forbidden`, `not_found`, `conflict`, `limit`, `too_many_requests`, `broker` or `internal`. A connection that fails raises `httpx`'s own error.

## Retries

Operations that create something, such as `request_run`, accept **`idempotency_key=`**. Send the same key with each retry, and the server does the work once, answering each retry with the first answer:

```python
from agentfellows import idempotency_key

key = idempotency_key()
af.request_run(agent_id=writer["id"], task="Announce release v2.4", idempotency_key=key)
```

The client doesn't retry on its own; an `httpx.Client` of your own, passed in as `http_client=`, can.

## Answers on a canvas

An agent with `canvas` turned on can show a decision, a plan or a table, and a person answers on your page. Your backend reads the canvases and puts the person's choice back. The page never holds a key, and the key that answers needs only the scope `runs:answer`. The guide page [Show answers on a canvas](../docs/guide/src/canvas.md) tells the whole story.

```python
# Everything the run showed, each canvas with the answers given so far.
canvases = af.list_run_canvases(run_id)["canvases"]
# canvases[0]["messages"] goes to <agent-canvas>, and canvases[0]["text"] is Markdown for anything else.

# The person chose. `choice` is what the canvas's own `canvas-action` event carries.
kept = af.answer_run_canvas(
    run_id,
    1,
    "decision_1",
    choice="pg",
    note="Only if we can export later.",
    idempotency_key=idempotency_key(),
)
print(kept["status"], kept.get("woken"))  # "answered", and whether the agent was woken now
```

`get_run_canvas(run_id, n)` reads one canvas. Sending the same answer again is safe: it answers `already: true` and wakes the agent once. A different answer to a question that was answered is refused with `409` and the code `already_answered`.

The AG-UI stream of `run_ag_ui` carries each canvas as a `CUSTOM` event named `canvas`, and each answer as one named `canvas_answer`. Their values are plain dicts: `canvas` has `id`, `n`, `surfaceId`, `catalogId`, `messages`, `text`, `fallback`, `outside` and `answers`, and `canvas_answer` has `id`, `n`, `block` and `answer`.

## Webhook calls

The server signs each call it makes to one of your webhook tools, and each batch of events it delivers, with the project's webhook secret, in the `Fella-Signature` header. Please check it before acting on the call, using the body exactly as it arrived:

```python
from agentfellows import SIGNATURE_HEADER, verify_webhook


async def publish(request):  # a Starlette handler
    body = await request.body()
    if not verify_webhook(SECRET, request.headers.get(SIGNATURE_HEADER), body):
        return Response(status_code=401)
    return publish_post(json.loads(body))
```

A signature older than five minutes isn't accepted. `sign_webhook(secret, body)` signs a body as the server does, for your own tests.

## Working on it

```sh
uv sync
uv run scripts/generate.py           # after openapi.json changes
uv run scripts/generate.py --check   # what CI runs
uv run ruff check . && uv run ruff format --check .
uv run pyright
uv run pytest                        # builds fella-server and tests against it
```

The tests use Postgres, at `AGENTFELLOWS_CONTROL_PLANE_TEST_DATABASE_URL` or `postgres://postgres:postgres@127.0.0.1:5439/postgres`. Each run creates a database of its own.

| File | What it is |
|---|---|
| `scripts/generate.py` | Writes the two generated files from `control-plane/server/openapi.json` |
| `src/agentfellows/_client.py` | Generated: `Client` and `AsyncClient` |
| `src/agentfellows/types.py` | Generated: a `TypedDict` for each record |
| `src/agentfellows/_base.py` | By hand: how a request is built and an answer read, `ApiError`, `OMIT` |
| `src/agentfellows/webhook.py` | By hand: `verify_webhook` and `sign_webhook` |
| `wrong/` | A file `pyright` is expected to reject, checked by a test |
