# agentfellows (the Python SDK)

The Python client of `fella-server`'s `/v1`, as `sdk/` is the TypeScript one. Part of AgentFellows, the open-source backend for agent apps. Written for strangers. Its design is control-plane RFC 0063.

## Objective

A Python application calls every operation of `/v1` with a method an editor completes and a type checker checks, and never writes a path, a header or an error's parsing by hand.

## Rules

- **Generated from `openapi.json`, never edited by hand:** `src/agentfellows/_client.py` and `types.py`. Change the description or `scripts/generate.py`, then run `uv run scripts/generate.py`. CI fails when they differ.
- **Only `/v1`.** The package uses the server as any application would, and no other product's code.
- **One dependency, `httpx`.** A second needs a reason an application's author would accept.
- **Nothing checked at run time.** Types are for editors and type checkers; an answer with a new field still reads.
- **An operation with no method** is named in `LEFT_OUT` in the generator, with why, and in `tests/test_generated.py`.
- **Plain Python:** functions and small classes, explicit types at public boundaries, `pyright` in strict mode, comments that say why.
- **Tests** run against a real `fella-server` on a database of their own.
- Before finishing: `uv run scripts/generate.py --check`, `uv run ruff check .`, `uv run ruff format --check .`, `uv run pyright`, `uv run pytest`.
- Commit scope: `sdk-python`.
- License: Apache 2.0.
