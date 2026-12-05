# The gateway

The gateway runs inside `aw`, on your machine, and is the only part that holds your model key. Every model call from the sandbox ends here.

For each call it:

1. Checks the edge secret and the session token.
2. Refuses the call if the session's time is up or its budget is spent.
3. Refuses a model other than the one the session allows, when `agent.model` is set.
4. Adds your key and sends the call on.
5. Prices the reply from its tokens, adds it to the session's spend, and records it.

## The key

`aw` reads it from `AW_UPSTREAM_API_KEY`, or `ANTHROPIC_API_KEY`. `--upstream` sends calls to another service with Anthropic's Messages API, such as Ollama.

## Budgets

```yaml
budget:
  tokens: 500000
  cost_usd: 2.00
```

A call is refused once either is reached, and the session ends as `budget_exhausted`. Calls already running finish, so the total can pass the budget by one reply.

## Prices

Each reply is priced from a built-in table of models, per million tokens, including cache reads and writes. `aw prices` shows the table in effect. Your own rows, in `~/.agent-workspace/prices.toml`, add a model or change a price:

```toml
[[model]]
prefix = "qwen2.5"
input = 0
output = 0
```

A model missing from the table is charged at the highest price in it, so an unknown model never runs for free by accident.

## Models

With `agent.model` set, the harness is told to use that model and the gateway refuses any other. `agent.small_model` allows a second one, for the harness's background work. `agent.effort` sets how hard the model thinks, on models that accept it.
