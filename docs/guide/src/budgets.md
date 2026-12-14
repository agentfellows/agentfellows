# Budgets

A budget limits what agents spend in a day, a week or a month. The server checks every budget before a run starts.

The examples use the [SDK](sdk.md)'s client, `fella`.

```ts
await orThrow(
  fella.PUT("/v1/budgets", { body: { scope: "project", period: "month", limit_usd: 200 } }),
);
await orThrow(
  fella.PUT("/v1/budgets", {
    body: { scope: "label", scope_id: "release:2.4", period: "week", limit_usd: 5 },
  }),
);
const { budgets } = await orThrow(fella.GET("/v1/budgets"));
```

```python
fella.set_budget(scope="project", period="month", limit_usd=200)
fella.set_budget(scope="label", scope_id="release:2.4", period="week", limit_usd=5)
budgets = fella.list_budgets()["budgets"]
```

| Scope | Counts |
|---|---|
| `project` | Every run |
| `group` | A group's agents, with its subgroups |
| `member` | One agent |
| `label` | Runs with a label |

Days, weeks and months are in UTC. A week starts on Monday.

## What a run may spend

A run may spend the least of:

- its own `budget_usd`
- what is left of its agent's daily budget
- what is left of each budget it counts against

A run that reaches its limit ends with the outcome `budget_exceeded`. When a budget is spent, new runs end as `blocked`, with the reason.

## Prices

Costs come from a price table. `aw prices` shows it. To add or change a price, edit `aw/prices.toml` in your system's folder. A model with no price is charged the highest price in the table.

Reference: [Budgets API](api/budgets.md).
