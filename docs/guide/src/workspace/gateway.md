# The gateway

The gateway runs inside `aw`, on your machine, and is the only part that holds your model key. Every model call from the sandbox ends here.

For each call, the gateway:

1. Checks the edge secret and the session token.
2. Turns the call away if the session's time is up or its budget is spent.
3. Turns away any model other than the one the session allows, when `agent.model` is set.
4. Adds your key and sends the call on.
5. Prices the reply from its tokens, adds it to the session's spend, and records it.

## The key

`aw` reads the key from `AW_UPSTREAM_API_KEY`, or from `ANTHROPIC_API_KEY`. With `--upstream`, calls go to another service that has Anthropic's Messages API, such as Ollama.

## Budgets

```yaml
budget:
  tokens: 500000
  cost_usd: 2.00
```

Once either limit is reached, further calls are turned away and the session ends as `budget_exhausted`. Calls that are already running finish, so the total can pass the budget by one reply.

## Prices

Each reply is priced from a built-in table of models, per million tokens, including cache reads and writes. `aw prices` shows the table in effect. You can add a model or change a price with your own rows in `~/.agent-workspace/prices.toml`:

```toml
[[model]]
prefix = "qwen2.5"
input = 0
output = 0
```

A model that is missing from the table is charged at the highest price in it, so an unknown model never runs for free by accident.

## Models

With `agent.model` set, the harness is told to use that model and the gateway turns away any other. `agent.small_model` allows a second model, for the harness's background work. `agent.effort` sets how hard the model thinks, on models that accept it.

## Next steps

- Write a session's budget and model in [the session file](session-file.md).
- Choose a harness and a sandbox in [Agents and sandboxes](agents.md).
