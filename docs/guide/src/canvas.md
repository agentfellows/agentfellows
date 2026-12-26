# Show answers on a canvas

An agent usually answers in text. Many answers are something else: a choice between options with a recommendation, a plan in milestones, a table, a warning. With a canvas, your agent can show those as they are, your page draws them in your own look, and the person's choice goes back to the agent, even days later.

The agent sends only data. It never writes HTML or scripts, and your page decides how everything looks. A visitor's page never holds an AgentFellows key, because your backend does.

## Before you start

You'll need the [SDK](sdk.md)'s client, `fella`, an agent as [Create and run agents](agents.md) shows, and a run's id, `runId`. The pictures are drawn by [agent-canvas](https://github.com/agentfellows/agent-canvas), a small open-source library for the page. It isn't published as a package yet, so for now you add it from a clone of its repository, as its README explains.

## Turn on canvases

Set `canvas` in the agent's settings:

```ts
await orThrow(
  fella.PUT("/v1/agents/{id}/settings", {
    params: { path: { id: agentId } },
    body: {
      instructions: "Help the person plan their move. Ask when a choice is theirs to make.",
      canvas: "on",
      daily_budget_usd: 5,
    },
  }),
);
```

```python
fella.revise_agent(
    agent_id,
    instructions="Help the person plan their move. Ask when a choice is theirs to make.",
    canvas="on",
    daily_budget_usd=5,
)
```

`on` is saved as the name of the newest catalog the server has, today `results/v2`, and `off` turns canvases off. The name is saved with the revision of the settings, so a newer server never changes the blocks an agent already uses. That lets you upgrade your page first and the agent's setting second. In the console, the same choice is under **Answers on a canvas** on an agent's settings page.

## What the agent sees

An agent with `canvas` on is given one more tool, `show`, and short instructions on when to use it. The catalog has fourteen blocks: callouts, tags and highlights, tables, charts and key facts, steps, timelines, milestones and progress, and two blocks that ask a question, a decision and a confirmation. `show` works with every harness, and a subagent isn't given it.

The server checks each call against the catalog. When a call is wrong, the agent is told in plain words what to fix and tries once more. When the second try is wrong too, the agent's words are kept as plain text, so a person never sees a broken canvas.

When a canvas holds a question, `show` tells the agent to finish its turn. The agent doesn't wait, and holds no sandbox while the person thinks. When the person answers, the agent is woken with a message such as:

> You asked: Which database should we use? The person chose: SQLite [sqlite] (you recommended Postgres).

A person who chooses none of the options, and a person who adds a note, are told to the agent in their own words. To let the agent remember what it asked, give its runs a `thread:` label, as [Give agents memory](memory.md#keep-a-conversation-going) shows. A woken run then also reads the earlier exchanges, with the text of each canvas it showed.

## The one-question rule

A canvas holds at most one question, a `Decision` or a `Confirm`. If the agent has two things to ask, it shows one, waits for the answer, and shows the next. That way each answer is one wake, and the agent always knows which question was answered.

Every decision also gets a quiet "None of these" button that the canvas adds itself, with a place for a note of up to 1,000 characters.

## Read the canvases

Your backend reads what a run showed, with the answers given so far:

```ts
const { canvases } = await orThrow(
  fella.GET("/v1/runs/{id}/canvases", { params: { path: { id: runId } } }),
);
for (const c of canvases) {
  console.log(c.n, c.catalogId, c.text, c.answers);
}
```

```python
for c in fella.list_run_canvases(run_id)["canvases"]:
    print(c["n"], c["catalogId"], c["text"], c["answers"])
```

Each canvas has these fields:

| Field | What it holds |
|---|---|
| `n` | Its place in the run, from 1 |
| `messages` | What the web component and the React component take to draw it |
| `text` | The same canvas as Markdown, for anything that can't draw it |
| `answer` | The nested blocks as they passed the check |
| `catalogId` | The catalog it was made with. A page that doesn't know it shows `text` |
| `fallback` | `true` when the agent's words were kept as plain text |
| `outside` | `true` when the run had read content from outside, so a stranger may have written some of the words |
| `answers` | What people chose, by the question's block id, such as `decision_1`: `{ choice, declined?, note? }` |

A canvas is made once, when the agent shows it, and never changed. An old canvas draws as it did that day, whatever the server has become since. `GET /v1/runs/{id}/canvases/{n}` reads a single canvas.

The `outside` mark is for you to use. A research tool might show "drawn from web pages" beside the canvas, and a public page might refuse to draw it. The words are always drawn as plain text, never as markup, so a stranger's sentence can't become code on your page.

## Follow canvases as they arrive

The run's [AG-UI events](show-runs.md) carry canvases too. Two `CUSTOM` events matter here:

| Event | When | Its `value` |
|---|---|---|
| `canvas` | The agent showed a canvas. It takes the place of the `show` call's tool-call events | `id`, `n`, `surfaceId`, `catalogId`, `messages`, `text`, `fallback`, `outside` and `answers` |
| `canvas_answer` | A person answered a question, right after its canvas | `id`, `n`, `block` and `answer`, the same `{ choice, declined?, note? }` |

Their keys are `canvas.{id}` and `canvas.{id}.answered.{block}`, which never change, so a page that reloads shows each once. Follow the events as [Show a run's progress](show-runs.md#follow-a-runs-events) does, and pass only these two and `RUN_FINISHED` on to your page.

## Draw a canvas on your page

Your page draws the canvas with agent-canvas. In a React app, give the canvas's `messages` to `AgentCanvas`, and pass the answers already given as `settled`, so a question that was answered shows as settled:

```tsx
import { AgentCanvas } from "agent-canvas/react";

type Canvas = {
  n: number;
  messages: unknown[];
  answers: Record<string, { choice: string | null; declined?: boolean; note?: string }>;
};

export function Plan({ runId, canvases }: { runId: string; canvases: Canvas[] }) {
  return (
    <div style={{ maxWidth: 640 }}>
      {canvases.map((c) => (
        <AgentCanvas
          key={c.n}
          messages={c.messages}
          settled={c.answers}
          theme="follow-page"
          onChoice={(detail) =>
            fetch(`/api/plans/${runId}/canvases/${c.n}/answers/${detail.sourceComponentId}`, {
              method: "PUT",
              headers: { "content-type": "application/json" },
              body: JSON.stringify(detail.context),
            })
          }
        />
      ))}
    </div>
  );
}
```

With `theme="follow-page"` the canvas takes your page's font and colours. A page without React uses the web component `<agent-canvas>` in the same way: call `canvas.receive(message)` for each message, `canvas.settle(block, context)` for each answer, and listen for the `canvas-action` event. Its `detail.context` is exactly the body of the answer, `{ choice: "pg" }`, `{ choice: "pg", note: "..." }` or `{ choice: null, declined: true }`, so the page passes it on as it is.

The page calls only your own routes. Its network panel shows no AgentFellows address and no key.

## Send the person's choice back

The page tells your backend, and your backend puts the choice to the server with an API key. Check first that the run belongs to the visitor who is answering. The server can't know that, because the visitors are your application's own people.

```ts
// A route in your backend, such as PUT /api/plans/:run/canvases/:n/answers/:block.
async function answer(runId: string, n: number, block: string, choice: unknown): Promise<Response> {
  const kept = await orThrow(
    fella.PUT("/v1/runs/{id}/canvases/{n}/answers/{block}", {
      params: { path: { id: runId, n, block } },
      body: choice as Schemas["CanvasChoice"],
    }),
  );
  return Response.json(kept);
}
```

```python
from starlette.requests import Request
from starlette.responses import JSONResponse

# A Starlette route in your backend, such as PUT /api/plans/{run}/canvases/{n}/answers/{block}.
async def answer(request: Request) -> JSONResponse:
    body = await request.json()
    kept = await fella.answer_run_canvas(
        request.path_params["run"],
        int(request.path_params["n"]),
        request.path_params["block"],
        **{k: body[k] for k in ("choice", "declined", "note") if k in body},
    )
    return JSONResponse(kept)
```

The Python route uses `AsyncClient`, as [the SDK](sdk.md#use-async-in-python) shows.

The key needs the scope `runs:answer`, which is separate from every other scope. A backend that starts runs and reads their canvases holds `runs:start` and `runs:read` as well. If you like, give the answering route a key of its own with only `runs:answer`, so it can answer canvases and do nothing else:

```ts
await orThrow(
  fella.POST("/v1/keys", { body: { name: "Plan answers", scopes: ["runs:answer"] } }),
);
```

```python
fella.create_key(name="Plan answers", scopes=["runs:answer"])
```

### What the server answers

| The answer | When |
|---|---|
| `200` with `status: "answered"` and `woken` | The choice was kept. `woken` is `true` when the agent was woken now. |
| `200` with `already: true` | The same choice was sent before. Nothing is done a second time, and a wake that failed is tried again |
| `409` with `already_answered` | Another choice was kept first. The body holds it. The agent can ask again in a new canvas, which is a new question |
| `409` with `stopped` | The run was stopped by a person or the kill switch. The canvas is closed |
| `410` with `gone` | The canvas was deleted because the project keeps canvases for a number of days. See [How long canvases are kept](#how-long-canvases-are-kept) |
| `422`, or `400` for a body of the wrong shape | The choice isn't one the canvas offered. The code in `error.code` says why |

When the run is still going, the choice is kept at once and the agent is woken when the run ends, so `woken` is `false` until then. A person can answer minutes or days later, because a question has no expiry. A key with an `Idempotency-Key` header works as for other requests that create something.

A choice is not an approval. It releases no action, and the tools' own rules still hold after the wake. If the agent asks "may I send this email?" and the person says yes, the sending tool still waits for [an approval](approvals.md) when it needs one, and it is still held back after the run read outside content.

## Look back over every question

A run's canvases show one run. To see what agents have asked this week, which questions still wait, and how often people took the recommendation, read the project's questions. Newest first, each with its answer, who gave it and when:

```ts
const { questions, summary, cursor } = await orThrow(
  fella.GET("/v1/questions", { params: { query: { state: "open", limit: 20 } } }),
);
```

```python
page = fella.list_questions(state="open", limit=20)
```

The filters are `since` and `until` (times), `agent` (an agent's id), `state` (`open` or `answered`) and `outcome` (`recommended`, `other` or `declined`). Each question names its run, canvas number and block, its options and the recommended one, and an `answer` with `choice`, `declined`, `note`, `answered_by` and `answered_at`. Its `outcome` says what the answer came to, and is `null` while the question waits.

`summary` gives three plain figures for the period and agent you asked about, whatever the state: `asked`, `answered`, `recommended` (answers that took the recommendation) and `declined`. The share of answers that took the recommendation is `recommended` over `answered`. When `cursor` is not `null`, pass it back as `cursor` to read the next page.

The list needs `runs:read`. It holds what agents and people wrote, so a viewer's session is refused, as it is for a run's output. An answer's note stays in the list. The audit log keeps only that an answer was given and how long its note was.

## How long canvases are kept

A canvas is kept as long as its run. If you must keep less, for privacy law or your own rules, set `canvas_days`. A canvas older than that many days is deleted with its questions and answers, once a day:

```ts
await orThrow(fella.PUT("/v1/canvases/settings", { body: { canvas_days: 90 } }));
```

```python
fella.set_canvas_settings(canvas_days=90)
```

A number from 1 to 3650 sets it. `null` turns it off again. Changing it needs the scope `policy:write`, which an admin holds, and it is also the section `canvas` of the project's [settings document](settings.md). Each day's prune writes one `canvas.pruned` entry to the audit log with how many canvases, answers and questions it deleted, and none of their words.

After the prune the run keeps its own record: its task, output and events, and the `show` call among its tool calls. Delete the run itself if that must go too. Reading a deleted canvas, or answering one, gives `410` with the code `gone`. Your page keeps the text it already has. A run's next canvas never takes the number of one that was deleted.

## Limits

| What | The limit |
|---|---|
| One `show` call | 256 KB, at most 200 blocks, 500 rows in a table, 1,000 points in a chart and 10,000 characters in a string |
| Canvases in one run | 20, and 1 MB in all. The next `show` is refused with the reason and the agent answers in text |
| A person's note | 1,000 characters |
| The body of an answer | 4 KB |

## In the console

A run's page shows what it showed on canvases, read only. Each answered question appears settled with its note, and a canvas that still waits for an answer is shown as text and says so. The console never answers for a person: the answer comes from your own page. The Questions page, beside Approvals, lists every question across runs with the three figures above, read only. A viewer does not see it.

## Next steps

- Show the rest of the run beside the canvas with [Show a run's progress](show-runs.md).
- Decide who may see a run's words with [Manage keys and sign-ins](keys-and-passkeys.md).

Reference: [Sandboxed agents API](api/agents.md).
