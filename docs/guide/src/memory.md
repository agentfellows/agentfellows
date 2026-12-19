# Memory

Agents remember things between runs. Each run starts with the few records that best fit its task, and when a run ends, its result is remembered too.

The examples use two clients of the [SDK](sdk.md): `fella`, with your application's key, and `person`, with a signed-in person's session.

## What an agent keeps

| Kind | Example |
|---|---|
| `fact` | Releases go out on Thursdays |
| `lesson` | The editor removed the jokes last time |
| `preference` | The editor reads the weekly digest on Mondays |
| `episode` | What happened in a run. The server writes these |

Your application can add a record:

```ts
const record = await orThrow(
  fella.POST("/v1/agents/{id}/memory", {
    params: { path: { id: agentId } },
    body: { kind: "preference", text: "The editor reads the weekly digest on Mondays.", trust: "trusted" },
  }),
);
```

```python
record = fella.write_agent_memory(
    agent_id,
    kind="preference",
    text="The editor reads the weekly digest on Mondays.",
    trust="trusted",
)
```

To let an agent keep and search its own notes, give it the tools `memory_remember`, `memory_recall` and `memory_forget`.

## Reading and correcting memory

```ts
const memory = await orThrow(
  fella.GET("/v1/agents/{id}/memory", {
    params: { path: { id: agentId }, query: { q: "digest" } },
  }),
);
```

```python
memory = fella.list_agent_memory(agent_id, q="digest")
```

A person can forget a record, mark it trusted or untrusted, and share it with the agent's group or with the whole project. `GET /v1/agents/{id}/memory/export` exports an agent's notes, and `GET /v1/runs/{id}/memory` shows what a run was given.

## Notes every run gets

```ts
await orThrow(
  person.PUT("/v1/project/notes", { body: { text: "We make a search engine for recipes." } }),
);
await orThrow(
  person.PUT("/v1/agents/{id}/core-notes", {
    params: { path: { id: agentId } },
    body: { text: "This agent writes for the release team." },
  }),
);
```

```python
person.set_project_notes(text="We make a search engine for recipes.")
person.set_agent_core_notes(agent_id, text="This agent writes for the release team.")
```

The project's notes go to every agent, while core notes go to one agent.

## Conversations

To keep a conversation going across runs, give its runs the same `thread:` label, such as `thread:42`. Each run then receives what was said before.

## How much a run is given

A run gets at most 600 tokens of memory. You can change that with `PUT /v1/memory/settings`, and 0 gives runs no memory.

Reference: [Memory API](api/memory.md).
