# Work with agents in rooms and briefs

Rooms and briefs let people and several agents work together. A room is a conversation between a person and agents, like a group chat. A brief is a piece of work that a team of agents finishes together: a lead agent plans it, members carry it out, and a person approves the result.

## Before you start

You'll need two clients of the [SDK](sdk.md): `fella`, with your application's key, and `person`, with a signed-in person's session. A room belongs to the person in it, so only a person's session can open one or read it. A brief can be opened by your application.

## Talk with agents in a room

This opens a room with one agent, asks a question, and reads the conversation:

```ts
const room = await orThrow(
  person.POST("/v1/rooms", { body: { title: "Release 2.4", agents: [agentId] } }),
);
await orThrow(
  person.POST("/v1/rooms/{id}/posts", {
    params: { path: { id: room.id } },
    body: { text: "What is left to write?" },
  }),
);
const { posts } = await orThrow(
  person.GET("/v1/rooms/{id}/posts", { params: { path: { id: room.id } } }),
);
```

```python
room = person.open_room(title="Release 2.4", agents=[agent_id])
person.say_in_room(room["id"], text="What is left to write?")
posts = person.room_posts(room["id"])["posts"]
```

Here is how a room works:

- **Each message wakes the agents.** Every agent in the room starts a run, labelled `room:<id>`, and answers once for what it missed. Its answer appears in the room when its run ends.
- **A lead answers first.** A room can have up to 8 agents. If you choose a lead, it answers first. With no lead, every agent answers.
- **The room can change.** A person can add an agent with `POST /v1/rooms/{id}/members`, and the agent reads the room's whole history. `DELETE /v1/rooms/{id}/members/{agent}` takes one out, and the last agent always stays. `PUT /v1/rooms/{id}/lead` sets or clears the lead.
- **Messages stay private.** The audit trail records each message's size, never its text.

## Hand a piece of work to a team

A brief has a lead, who plans the work, and up to 8 members, who carry it out. When you open one, the lead is woken to plan it:

```ts
const brief = await orThrow(
  fella.POST("/v1/briefs", {
    body: {
      title: "Release notes for 2.4",
      request: "Write the notes and a short announcement.",
      lead_id: leadId,
      members: [agentId],
      budget_usd: 3,
    },
  }),
);
```

```python
brief = fella.open_brief(
    title="Release notes for 2.4",
    request="Write the notes and a short announcement.",
    lead_id=lead_id,
    members=[agent_id],
    budget_usd=3,
)
```

A brief stops when it reaches its budget or its number of runs. Unless you set them with `budget_usd` and `max_runs`, those are $2 and 12 runs.

## Follow a brief's progress

A brief moves through these states:

| State | What it means |
|---|---|
| `planning` | The lead is planning the work |
| `working` | Members are carrying out their pieces |
| `waiting` | The lead is waiting on a person, and `waiting_for` says why |
| `proposed` | The lead has proposed a result for a person to decide |
| `done` | A person approved the result |
| `stopped` | It reached its budget or number of runs, or someone stopped it |

`GET /v1/briefs/{id}` gives the brief's plan, state, proposal and what its runs have cost. Its entries tell the story, oldest first: the request, plans, results, proposals, decisions, what people said, and notes:

```ts
const { entries } = await orThrow(
  fella.GET("/v1/briefs/{id}/entries", { params: { path: { id: brief.id } } }),
);
```

```python
entries = fella.brief_entries(brief["id"])["entries"]
```

A person can add a message with `POST /v1/briefs/{id}/entries`, which wakes the lead with it, unless a proposal is waiting for a decision.

## Approve or return the result

The team's result is one proposal. A person can approve it, which ends the brief as `done`, or return it with a comment, which wakes the lead with that comment:

```ts
await orThrow(
  person.POST("/v1/briefs/{id}/decide", {
    params: { path: { id: brief.id } },
    body: { decision: "return", comment: "Make the announcement shorter." },
  }),
);
```

```python
person.decide_brief(
    brief["id"], decision="return", comment="Make the announcement shorter."
)
```

Deciding takes a person's session, never an API key. To end a brief early, `POST /v1/briefs/{id}/stop` stops it, and no agent is woken for it again.

## Next steps

- Split work inside a single run with [subagents](subagents.md).
- Keep spending in check with [spending limits](budgets.md).
- Tell people when a proposal is ready with [notifications](notifications.md).

Reference: [Rooms & briefs API](api/rooms-and-briefs.md).
