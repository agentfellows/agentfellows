# Show a run's progress

While an agent works, your page can show what it is doing: its text as it writes, each tool it calls, an approval it waits for, and what the run cost. The server describes each run as a stream of [AG-UI](https://docs.ag-ui.com) events, a common format for agent interfaces.

## Before you start

You'll need the [SDK](sdk.md)'s client, `fella`, and a run's id, `runId`, from [starting a run](agents.md#start-a-run). Call the server from your application's backend, which keeps the API key out of the browser, as the last section shows.

## Follow a run's events

Ask for the run's events in a loop until it ends:

```ts
let known = 0;
for (let ended = false; !ended; ) {
  const run = await orThrow(
    fella.GET("/v1/runs/{id}/ag-ui", {
      params: { path: { id: runId }, query: { known, wait: 20 } },
    }),
  );
  for (const { event } of run.events.slice(known)) console.log(event);
  known = run.events.length;
  ended = run.ended;
}
```

```python
known = 0
ended = False
while not ended:
    run = fella.run_ag_ui(run_id, known=known, wait=20)
    for item in run["events"][known:]:
        print(item["event"])
    known = len(run["events"])
    ended = run["ended"]
```

`known` is how many events you already have. With `wait`, the server holds the request open for up to that many seconds until there are more, so the loop doesn't spin. Each event also comes with a `key` that never changes, so a page that reloads can show each event once.

## What each event means

| Event | What it shows | Fields worth reading |
|---|---|---|
| `RUN_STARTED` | The run began | `runId` |
| `TEXT_MESSAGE_START`, `_CONTENT`, `_END` | The agent's text | `delta`, the text |
| `TOOL_CALL_START`, `_ARGS`, `_END` | A tool call | `toolCallName`, and the arguments as JSON text in `delta` |
| `TOOL_CALL_RESULT` | The tool's answer, or why it was refused | `content`, up to 4,000 characters |
| `CUSTOM` named `approval` | An approval and its status | `value`, with the `id`, `tool`, `arguments` and `status` |
| `CUSTOM` named `cost` | What the run cost | `value.usd` |
| `RUN_FINISHED` | The run ended | `result.outcome` |
| `RUN_ERROR` | The run ended without finishing | `code`, the outcome, and `message` |

## Show the events on a page

This turns each event into something a person can read. Pass it each `event` from the loop above:

```ts
type AgUiEvent = { type: string; [field: string]: unknown };

function show(event: AgUiEvent): void {
  switch (event.type) {
    case "TEXT_MESSAGE_CONTENT":
      console.log(String(event.delta));
      break;
    case "TOOL_CALL_START":
      console.log(`Calling ${String(event.toolCallName)}`);
      break;
    case "TOOL_CALL_RESULT":
      console.log(`Answer: ${String(event.content).slice(0, 80)}`);
      break;
    case "CUSTOM":
      if (event.name === "cost") {
        const { usd } = event.value as { usd: number | null };
        console.log(`Cost: $${(usd ?? 0).toFixed(4)}`);
      }
      break;
    case "RUN_ERROR":
      console.log(`The run ended ${String(event.code)}: ${String(event.message)}`);
      break;
  }
}
```

```python
def show(event: dict) -> None:
    match event["type"]:
        case "TEXT_MESSAGE_CONTENT":
            print(event["delta"])
        case "TOOL_CALL_START":
            print(f"Calling {event['toolCallName']}")
        case "TOOL_CALL_RESULT":
            print(f"Answer: {event['content'][:80]}")
        case "CUSTOM" if event["name"] == "cost":
            print(f"Cost: ${event['value']['usd'] or 0:.4f}")
        case "RUN_ERROR":
            print(f"The run ended {event['code']}: {event['message']}")
```

In TypeScript, each event is typed as a plain object, so the example names its fields with `AgUiEvent`. Call it as `show(event as AgUiEvent)`.

## When a person must decide

A run that ends with an approval waiting has `RUN_FINISHED` with the outcome `interrupt`, and each interrupt's `id` is the approval's. Show it on your page and [let the person decide](approvals.md#approve-or-decline-with-a-passkey). When the run has a `thread:` label, deciding wakes the agent again in the same conversation.

## Keep the key on your backend

Your page asks your backend, and your backend asks the server with its key. The browser never holds the key:

```ts
// A route in your backend, such as GET /runs/:id/events?known=0.
async function runEvents(runId: string, known: number): Promise<Response> {
  const page = await orThrow(
    fella.GET("/v1/runs/{id}/ag-ui", {
      params: { path: { id: runId }, query: { known, wait: 20 } },
    }),
  );
  return Response.json(page);
}
```

```python
from starlette.requests import Request
from starlette.responses import JSONResponse

# A Starlette route in your backend, such as GET /runs/{id}/events?known=0.
async def run_events(request: Request) -> JSONResponse:
    known = int(request.query_params.get("known", "0"))
    page = await fella.run_ag_ui(request.path_params["id"], known=known, wait=20)
    return JSONResponse(page)
```

The Python route uses `AsyncClient`, as [the SDK](sdk.md#use-async-in-python) shows, so waiting for events doesn't hold up other requests.

## Next steps

- Let a person approve a waiting call with [Require approval](approvals.md).
- Let an agent show a choice, a plan or a table, and hear the person's answer, with [Show answers on a canvas](canvas.md).
- See a complete page that shows runs in the [news desk](https://github.com/agentfellows/agentfellows/tree/main/examples/news-desk) example.

Reference: [Sandboxed agents API](api/agents.md).
