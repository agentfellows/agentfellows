# RFC 0063: The Python SDK

**Status:** Accepted, 2026-12-11, every question answered as recommended; built on 2026-12-11: [`sdk-python/`](../../../sdk-python/), the guide's [SDK page](../../../docs/guide/src/sdk.md) in both languages, [`examples/support-desk/`](../../../examples/support-desk/), and Python on the landing page, in the site's repository.

## In one paragraph

`agentfellows`, a Python package for `/v1`, as `@agentfellows/sdk` is for TypeScript ([RFC 0003](0003-the-typescript-sdk-and-the-demo-app.md)). It has a method for each operation in `openapi.json` that an application calls, named after the operation (`request_run`, `list_runs`), with a sync client and an async client. Path parameters are positional, query parameters and body fields are keyword arguments, and the types of bodies and answers are generated from the description as `TypedDict`s. A refusal raises `ApiError`. Beside the generated part, a few helpers are written by hand: checking a webhook call's signature, idempotency keys, uploads and the answers that are text. Its only dependency is `httpx`. Then a small Python example application, and the landing page's code in Python beside TypeScript.

## Words used here

- **Operation:** one route and method of `/v1`, with its `operationId` in `openapi.json`, such as `requestRun` for `POST /v1/runs`. There are 233.
- **Generated:** written by a script from `openapi.json` and kept in the repository. A check fails when the committed file differs from what the description makes.
- **Answer:** the JSON the server returns, given to the caller as a `dict`.

## Why

Most agent applications are written in Python, and the libraries their authors already use for models and evaluation are Python libraries. Today such an application calls `/v1` with `httpx` or `requests` by hand: it writes each path, reads each error, and checks a webhook call's signature with its own code. The TypeScript SDK removed that work for TypeScript; nothing does for Python.

## How others do it

- **The model providers' SDKs** (OpenAI's, Anthropic's) are generated from an OpenAPI description. Each has a sync `Client` and an `AsyncClient` on `httpx`, a method for each operation grouped under resources (`client.messages.create`), request parameters typed as `TypedDict`s and answers as Pydantic models.
- **Stripe's** client has `client.customers.create(params)`. Its resources are written by hand, with the types generated.
- **`openapi-python-client`** generates a module for each operation, with `attrs` classes for every schema, from any description.

Grouping under resources reads well when the API's tags are fine-grained. `/v1`'s 16 tags are broad: `agents` holds agents, runs, sessions and settings. The operation's own name is already the name the reference documents.

## The design

### 1. The package

- **Name:** `agentfellows`, imported as `agentfellows`. Not published while releases are parked, like the TypeScript package. Whether the name is free on PyPI is checked before the first release.
- **Where:** `sdk-python/` in this repository, beside `sdk/`, with its own README, tests, version and CI workflow, `.github/workflows/sdk-python.yml`.
- **Python 3.11 or later.** `typing.NotRequired` and `Self` are there from 3.11.
- **One dependency, `httpx`,** for HTTP/1.1 with keep-alive, timeouts and the same API for sync and async. Development uses `uv`, `ruff` for style and `pyright` in strict mode for types. The package is built with `hatchling`.

### 2. The client

```python
from agentfellows import Client

af = Client(base_url=os.environ["AF_URL"], key=os.environ["AF_KEY"])

writer = af.add_member(kind="agent", name="Release notes")
run = af.request_run(agent_id=writer["id"], task="Announce release v2.4", labels=["release:v2.4"])
run = af.get_run(run["id"])
for r in af.list_runs(status="running")["runs"]:
    print(r["task"], r["cost_usd"])
```

- **A method for each operation an application calls,** 228 of the 233, named in snake case from its `operationId`: `requestRun` becomes `request_run`, `listRuns` becomes `list_runs`. The methods sit on the client itself, so `af.` and a few letters in an editor lists them.
- **Five operations have no method,** since something else calls them:
  - `toolsMcp`, the agents' door to their tools;
  - `receiveHook`, which an outside service posts to;
  - `oauthCallback`, where a person's browser arrives from a service;
  - `getRunInput` and `getRunSkillFile`, which take a run's own inputs token.

  The generator holds this list, and fails on an operation with a security scheme it does not know.
- **Arguments:**
  - Path parameters are positional, in the path's order: `af.get_run(run_id)`.
  - Query parameters are keyword arguments: `af.list_runs(status="running", limit=50)`.
  - A JSON body's fields are keyword arguments too: `af.request_run(agent_id=..., task=...)`.
  - A body field named `from`, a reserved word in Python, is the argument `from_` and is sent as `from`. `setWakeSettings` and `moveFile` have one. The generator does the same for any reserved word.
  - An optional argument left out is not sent. Its default is `OMIT`, a marker of the package's own, so `None` always means JSON's `null`: `af.add_member(kind="person", person_id=None)` sends `"person_id": null`.
  - Two operations have a body field named like a path parameter (`replaceTool`'s `name`, `changeProfile`'s `id`). There, and where the body is not an object with fields (`setTier`, which takes `null` to clear a tier, and the settings maps of `setConnectorSettings` and `setConnectionSettings`), the body is one argument, `body=`.
- **Answers** are the JSON as `dict`s and `list`s, typed by the generated `TypedDict` of the operation's answer. An answer with no body, such as `204`, is `None`.
- **Answers that are not JSON:** `get_run_output` and `metrics` answer text, as `str`.
- **Uploads:** `upload_file` and `upload_agent_file` take `bytes` or a binary file object as `content=`, sent as `application/octet-stream`, or as the media type given in `content_type=`, which the server keeps with an agent's file.
- **The key:** an application's API key (`af_...`) or a person's session (`fs_...`), sent as `Authorization: Bearer`. It may be left out: eight operations take none, which are `health`, `openapi`, `metrics`, the two steps each of a person's registration and sign-in, and `recover_with_code`. A client with no key calls those, and the server refuses it the rest.
- **`Client` and `AsyncClient`** have the same methods; `AsyncClient`'s are `async def`. Both are context managers that close their connections, and both take an `httpx.Client` or `httpx.AsyncClient` of the application's own, for proxies, retries or tests.
- **Timeouts:** 30 seconds by default, set with `timeout=`. `GET /v1/notices/feed` waits up to `wait` seconds for a notice, at most 30, so its method allows `wait` and 10 seconds more.

### 3. Types

- **Generated from `openapi.json` into `agentfellows/types.py`:** a `TypedDict` for each of the 114 schemas, and for each operation's body and answer.
- A field the schema does not require is `NotRequired`. A nullable field is `X | None`, and an enum is a `Literal`.
- A schema with a field named by a reserved word (`WakeSettings` and `Insights` have `from`) is written in `TypedDict`'s call form, `TypedDict("WakeSettings", {"from": str, ...})`, so the key stays `from`.
- The types exist only for editors and type checkers. Nothing checks an answer at run time, so a new field in an answer never breaks an older client.

### 4. Errors

- A refusal or failure raises `ApiError`, with:
  - `status`, the HTTP status;
  - `code`, the server's: `invalid`, `unauthenticated`, `forbidden`, `not_found`, `conflict`, `limit`, `broker` or `internal`;
  - `message`, the server's sentence;
  - `request_id`, from `X-Request-Id`, to find the request in the server's log.
- A connection that fails raises `httpx`'s own error, unchanged.

### 5. Written by hand

- **`verify_webhook(secret, header, body)`:** the `Fella-Signature` check, with `hmac.compare_digest`, five minutes' tolerance, as the server's. `sign_webhook(secret, body)` signs a body, for an application's own tests.
- **Idempotency:** `idempotency_key()` returns a new key. The 9 operations that take one (`request_run`, `add_member`, `add_tool` and the others the description marks) take `idempotency_key=`, and the same key sent again is answered with the first answer.
- **Passkeys** stay in the browser: the TypeScript package's `@agentfellows/sdk/passkeys` serves a Python application's page as any other's. The application relays the `start` and `finish` steps with the generated methods.

### 6. Generation

- `sdk-python/scripts/generate.py` reads `control-plane/server/openapi.json` and writes `agentfellows/_client.py` (both clients) and `agentfellows/types.py`, formatted with `ruff`.
- CI runs it and fails when the result differs from what is committed, as `pnpm check:schema` does for TypeScript. A change to `/v1` that does not update the Python package fails its CI.
- A test checks that every `operationId` is a method of both clients or one of the five left out.

### 7. Tests

- `pytest` against a running `fella-server` on a fresh database, as the TypeScript SDK's and the server's tests run. One test for each kind of call: path, query, body, `body=`, `from_`, `None` sent as `null`, no answer, text, upload, idempotency, no key, a refusal.
- `verify_webhook` against the signatures the server's own tests make.
- `pyright --strict` over the package and its tests.

### 8. The example

`examples/support-desk/`: a support desk in Python, built with the package alone, as `examples/news-desk/` is built with the TypeScript one. One agent triages a ticket, drafts a reply through the application's webhook tool, and proposes a refund, which a person approves on the application's page with a passkey. One process on Starlette (question 4), with `AsyncClient`. Its page's passkey steps are plain JavaScript in the example, since a Python application has no step that strips TypeScript's types.

### 9. The landing page and the guide

- **The guide's SDK page** shows each example in both languages, in one frame with a switch whose choice is remembered. Its quickstart runs `examples/hello/` in either: `hello.ts`, or `hello.py` with `uv`.
- **The landing page:**
  - the three-step box ("Give agents your tools", "Send a task", "Act on what a person approved") gets a TypeScript and Python switch;
  - the feature grid's tabs gain `python` beside `typescript`, `curl` and `agent prompt`, a snippet for each of its 14 features;
  - "Add the SDK" shows both install lines.
- The page opens in TypeScript and remembers the language a visitor chose, for every block on the page. The choice is kept under the key the guide's switch uses, so it carries between the landing page and the guide.

## Not in this RFC

- Publishing to PyPI, as for npm.
- Pydantic models for answers. An application that wants them can build them from the `TypedDict`s.
- SDKs in other languages.
- A helper for paging. Nine list operations page with `before` or `after`, which are their methods' arguments; the application passes the last answer's.
- Retrying a failed request. `httpx`'s transport retries connections, and the application's own client can retry the rest.

## What does not change

- `/v1` and `openapi.json`: the package is built on them as they are.
- The TypeScript SDK and its examples.

## Steps

1. **The generator and the clients:** `generate.py`, `Client`, `AsyncClient`, `ApiError` and the types, with the drift check and the test that every operation has a method.
2. **The hand-written helpers:** `verify_webhook`, `sign_webhook`, idempotency, text answers and uploads, each with its tests against a running server.
3. **The guide:** the SDK page and the quickstart in both languages.
4. **The example:** `examples/support-desk/`, from a fresh clone with `fella up`.
5. **The landing page:** Python in the three-step box and the feature grid, and the remembered language.

## Exit criteria

- From a fresh clone, a person follows `examples/support-desk/`'s README and approves a refund that its agent proposed, and every step is in the audit log.
- A change to `openapi.json` without regenerating the package fails CI.
- `pyright --strict` passes over `examples/support-desk/`, and fails over a test file that names a field that does not exist.

## Questions

Answered on 2026-12-11, each as recommended.

1. **Methods on the client, named after each operation** (`af.request_run`), or grouped under resources (`af.runs.request`)? Recommended: on the client, since the tags are too broad to group by and the reference already names each operation.
2. **The folder `sdk-python/` beside `sdk/`,** or `sdk/` split into `sdk/typescript/` and `sdk/python/`? Recommended: `sdk-python/`. It leaves the TypeScript package, its workflow and the examples' paths as they are.
3. **Answers as `TypedDict`s with no checking at run time,** or Pydantic models? Recommended: `TypedDict`s. They need no dependency, and an answer with a new field still reads.
4. **The example on the standard library's HTTP server,** or on a small framework such as Starlette? Recommended: Starlette. The standard library has no async server, and a webhook handler written for it reads far from what a Python developer writes.
5. **The landing page's default language:** TypeScript, then the visitor's choice remembered? Recommended: yes.
