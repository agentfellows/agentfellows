# Hello

The smallest application on AgentFellows: one agent answers one question. The [quickstart](../../docs/guide/src/quickstart.md) says how to run it.

In TypeScript, with [`@agentfellows/sdk`](../../sdk/):

```sh
node --env-file=PATH/app.env hello.ts "What is a message queue?"
```

In Python, with [`agentfellows`](../../sdk-python/):

```sh
uv run --env-file PATH/app.env --with ../../sdk-python hello.py "What is a message queue?"
```

`app.env` is written by `fella init`.
