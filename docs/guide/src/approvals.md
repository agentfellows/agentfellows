# Approvals

An agent's action can wait until a person approves it.

When an agent calls a tool marked `needs_approval`, the server holds the call as an approval and tells the agent that it is waiting. A person approves or declines it, by default with a passkey. API keys cannot decide approvals.

The run may end before the person decides. If it belongs to a conversation (a `thread:` label), the agent is woken there with the decision.

## Decide an approval

The example uses the [SDK](sdk.md)'s client, `fella`. List what is waiting:

```ts
const { approvals } = await orThrow(
  fella.GET("/v1/approvals", { params: { query: { status: "pending" } } }),
);
```

```python
approvals = fella.list_approvals(status="pending")["approvals"]
```

The person decides on your page, with their passkey:

1. Your backend sends the person's `decision`, `approve` or `decline`, to `POST /v1/approvals/{id}/decide/start`, and gives the answer's `options` to the page.
2. The page asks for the passkey:

   ```ts
   import { usePasskey } from "@agentfellows/sdk/passkeys";

   const credential = await usePasskey(options);
   ```

3. Your backend sends the `credential`, `ceremony` and `decision` to `POST /v1/approvals/{id}/decide/finish`.

An approval expires after 48 hours, unless the tool sets `approval_hours`.

## Rules

Rules check every tool call against what the run did before. Set them with `PUT /v1/policy`:

```json
{
  "rules": [
    { "kind": "max_calls", "id": "few-posts", "tool": "posts.publish", "per_run": 1 },
    { "kind": "max_length", "id": "short", "tool": "posts.publish", "argument": "text", "chars": 280 }
  ]
}
```

| Rule | Refuses |
|---|---|
| `deny_pattern` | An argument that matches a pattern |
| `max_length` | An argument that is too long |
| `max_calls` | Too many calls in one run |
| `max_repeats` | The same call repeated with the same answer |
| `require_source` | A value that no earlier tool returned, such as an invented link |
| `numbers_from_source` | A number that its source does not state |

With `stop_after`, a rule ends the run after that many refusals.

## Outside content

Web pages and emails can contain instructions written by strangers. After a run reads outside content:

- A tool that sends something out is refused, unless it needs approval. Its approval is marked untrusted.
- The run can open web addresses from its task, from search results, and ones a person approved before. Any other address waits for a person.

Reference: [Approvals API](api/approvals.md).
