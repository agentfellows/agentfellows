# Set spending limits

Budgets limit what agents can spend in a day, a week or a month. The server checks every budget before a run starts, and a run stops when it reaches its limit, so spending stops where you set it.

You can set limits at three levels, and they work together:

- **A budget** for the whole project, a group, one agent or a label.
- **An agent's daily budget**, `daily_budget_usd` in its settings.
- **A run's own budget**, `budget_usd` when you start it.

## Before you start

You'll need the [SDK](sdk.md)'s client, `fella`.

## Set a budget

```ts
await orThrow(
  fella.PUT("/v1/budgets", { body: { scope: "project", period: "month", limit_usd: 200 } }),
);
await orThrow(
  fella.PUT("/v1/budgets", {
    body: { scope: "label", scope_id: "release:2.4", period: "week", limit_usd: 5 },
  }),
);
```

```python
fella.set_budget(scope="project", period="month", limit_usd=200)
fella.set_budget(scope="label", scope_id="release:2.4", period="week", limit_usd=5)
```

The first budget limits the whole project to $200 a month. The second limits the runs labelled `release:2.4` to $5 a week.

A budget's `scope` says which runs it counts:

| Scope | Counts |
|---|---|
| `project` | Every run |
| `group` | A group's agents, with its subgroups |
| `member` | One agent |
| `label` | Runs with a label |

Days, weeks and months follow UTC, and a week starts on Monday.

## See what has been spent

Each budget reports what has been spent since its period began, in `spent_usd`, from the project's ledger. A group's budget counts its subgroups too.

```ts
const { budgets } = await orThrow(fella.GET("/v1/budgets"));
for (const b of budgets) console.log(b.scope, b.period, b.spent_usd, "of", b.limit_usd);
```

```python
for b in fella.list_budgets()["budgets"]:
    print(b["scope"], b["period"], b["spent_usd"], "of", b["limit_usd"])
```

## What a run can spend

A run can spend up to the smallest of these:

- its own `budget_usd`
- what is left of its agent's daily budget
- what is left of each budget it counts against

A run that reaches its limit ends with the outcome `budget_exceeded`. Once a budget is used up, new runs end as `blocked`, together with the reason.

## Set the prices

Costs come from a price table, which `aw prices` shows. To add or change a price, you can edit `aw/prices.toml` in your system's folder. A model that has no price is charged the highest price in the table.

## Next steps

- Read what each run cost in `cost_usd`, as the [tutorial](tutorial.md) shows.
- Cap how many runs go at once with [limits](runs-at-once.md#limit-how-many-run-at-once).
- See every run and what it cost in the [console](console.md).

Reference: [Budgets API](api/budgets.md).
