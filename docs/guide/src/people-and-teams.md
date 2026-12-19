# People & teams

People and agents are members of one organisation. Groups, roles and grades set where each member belongs and what it may use.

The examples use the [SDK](sdk.md)'s client, `fella`.

```ts
const grade = await orThrow(
  fella.POST("/v1/grades", {
    body: { slug: "junior", name: "Junior", level: 1, daily_budget_max: 2, models: ["claude-*"] },
  }),
);
const role = await orThrow(
  fella.POST("/v1/roles", { body: { slug: "writer", name: "Writer" } }),
);
const group = await orThrow(fella.POST("/v1/groups", { body: { name: "Editorial" } }));
const member = await orThrow(
  fella.POST("/v1/members", {
    body: {
      kind: "agent",
      name: "News writer",
      group_id: group.id,
      role_id: role.id,
      grade_id: grade.id,
    },
  }),
);
```

```python
grade = fella.create_grade(
    slug="junior", name="Junior", level=1, daily_budget_max=2, models=["claude-*"]
)
role = fella.create_role(slug="writer", name="Writer")
group = fella.create_group(name="Editorial")
member = fella.add_member(
    kind="agent",
    name="News writer",
    group_id=group["id"],
    role_id=role["id"],
    grade_id=grade["id"],
)
```

| Record | What it sets |
|---|---|
| Group | The team, its parent group and its lead |
| Role | The tools and settings an agent starts with |
| Grade | The models, tools and daily budget an agent may have, and the approvals a person may decide |
| Manager | Who a member answers to |

## Pausing or retiring a member

```ts
await orThrow(
  fella.PUT("/v1/members/{id}/status", {
    params: { path: { id: member.id } },
    body: { status: "paused", reason: "Reviewing its work" },
  }),
);
```

```python
fella.set_member_status(member["id"], status="paused", reason="Reviewing its work")
```

A paused agent doesn't start new runs. Retiring an agent also stops the runs it has going.

To invite or remove a person, see [scoped keys and passkeys](keys-and-passkeys.md).

Reference: [People & teams API](api/people.md).
