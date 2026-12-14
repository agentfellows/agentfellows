# Run events

The server gives each run as [AG-UI](https://docs.ag-ui.com) events: the agent's text, its tool calls, its approvals and its cost. Your page can show them as they arrive.

The example uses the [SDK](sdk.md)'s client, `fella`, and a run's id, `runId`.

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

`known` is how many events you have. With `wait`, the server holds the request until there are more, for up to that many seconds.

| Event | What it shows |
|---|---|
| `RUN_STARTED` | The run began |
| `TEXT_MESSAGE_START`, `_CONTENT`, `_END` | The agent's text |
| `TOOL_CALL_START`, `_ARGS`, `_END`, `_RESULT` | A tool call and its answer |
| `CUSTOM` named `approval` | An approval and its status |
| `CUSTOM` named `cost` | What the run cost |
| `RUN_FINISHED`, `RUN_ERROR` | The run ended |

## When a person must decide

A run that ends with an approval waiting has `RUN_FINISHED` with the outcome `interrupt`. Each interrupt's `id` is the approval's. Show it on your page and [let the person decide](approvals.md#decide-an-approval).

Call the server from your application's backend, so the API key stays there.
