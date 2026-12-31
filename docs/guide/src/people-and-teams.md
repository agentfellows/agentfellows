# Organise people and agents

People and agents are members of one organisation, much like a company's chart. Groups, roles and grades set where each member belongs and what it may use. This lets you say, for example, that junior agents use only certain models and spend at most $2 a day, and that only senior people can approve a payment.

## Before you start

You'll need the [SDK](sdk.md)'s client, `fella`, with a key that has the scope `org:write`. To invite or remove people themselves, see [Manage keys and sign-ins](keys-and-passkeys.md).

## The four records

| Record | What it sets |
|---|---|
| Group | The team, its parent group and its lead |
| Role | The tools and settings an agent starts with |
| Grade | The models, tools and daily budget an agent may have, and the approvals a person may decide |
| Manager | Who a member answers to |

A role says what an agent starts with, and a grade says the most it may have. A writer role might start agents with a drafting tool, while a junior grade caps every agent in it at $2 a day, whatever its role.

## Build the organisation

This makes a grade, a role and a group, then adds an agent to them:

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

To add a person as a member, set `kind` to `person` and give their `person_id`. A member's `manager_id` names who they answer to.

If your application keeps its own copy of the organisation, it can choose each group's and member's `id`, so both copies use the same ones.

## Set what a grade allows

| Field | What it means |
|---|---|
| `level` | Its place in order. Higher is more senior |
| `models` | The models an agent may use, by name or by a prefix ending in `*`. Empty allows any |
| `default_model` | The model a new agent of this grade starts with. It must be one the grade allows |
| `daily_budget_max` | The most an agent's daily budget may be, in US dollars, up to $10,000 |
| `tools` | The tools an agent may be given. Leaving it out allows any |
| `max_tier` | The highest compute tier, from T0 to T5. Leaving it out caps nothing |
| `may_decide` | The kinds of approval a person in this grade may decide, such as `shell` for [guarded commands](command-rules.md#decide-a-waiting-command), or `*` for all |

When an agent's settings are saved, the server checks them against its grade. Settings that go beyond it, such as a model it may not use or a daily budget above the cap, are turned away, with each problem listed.

## Keep the tree sound

The server checks the organisation's shape on every change, so it always makes sense:

- A group can't sit inside itself, and a group's lead is a member of that group.
- No one answers to themself through others.
- Every group, role, grade and manager a member names belongs to the project.

`PUT /v1/members/{id}` changes a member's name, group, role, grade or manager, with the same checks.

## Pause or retire a member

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

| Status | What happens |
|---|---|
| `paused` | The member starts no new runs. Runs already going carry on |
| `retired` | Its runs that haven't ended stop, and it stops leading any group. Anyone who answers to it must answer to someone else first |
| `active` | It works again. A retired member comes back this way, and leads no group until given one |

Each change is recorded in the [audit trail](audit-log.md) with its reason.

In the console, an agent's page has **Pause** and **Retire**. A retired agent moves to the **Retired** list on the Agents page, and its own page offers **Bring back**.

## Delete an agent for good

Retiring is usually what you want: nothing is lost, and the agent can come back. When you want it gone, an admin can delete a retired agent. **This can't be undone.**

1. Retire the agent, and let its last run finish ending. This takes about a minute.
2. Open it from the **Retired** list on the Agents page.
3. Under **Delete forever**, type its name and press the button. You may be asked for your passkey again.

An application can call `DELETE /v1/members/{id}?name=...` with an admin's session. An API key can't delete an agent.

| Erased | Kept |
|---|---|
| Its settings and every earlier revision | The audit log's entries about it. They can't be changed, and they include each version of its settings with its instructions, and names such as those of uploaded files |
| Its memory, core notes and conversation summaries | What its runs cost, when they ran and how they ended. This still counts in budgets and insights |
| Its own folder of files, with earlier copies and uploads | What it wrote in shared files, and memory it shared with its group or the project |
| What its runs were asked and answered, their tool calls' contents and their canvases | Its messages in rooms and its part in briefs. It is no longer a member of any room |
| Its approvals, escalations, schedules, timers and access to files | Notifications already sent, and tasks it gave to other agents |
| Its own spending limit | Backups you made, until you delete them |

Connections and their keys belong to the project, so they stay for your other agents. If you moved the project's files to another place at some time, the agent's folder in the old place stays there too.

Because its approvals are erased, they no longer count in the insights' totals of decisions. Its name is free for a new agent, which starts with nothing of the old one.

## Next steps

- Set each agent's spending with [spending limits](budgets.md).
- Choose who can approve what with [approvals](approvals.md).
- Invite people with [Manage keys and sign-ins](keys-and-passkeys.md).

Reference: [People & teams API](api/people.md).
