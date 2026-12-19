# Approvals

An agent's action can wait until a person approves it.

When an agent calls a tool marked `needs_approval`, the server holds the call as an approval and tells the agent that it is waiting. A person then approves or declines it, by default with a passkey (a sign-in that uses the device's fingerprint, face or PIN). Approvals are decided by people, so an API key can't approve one. Your application starts the passkey step and the person finishes it.

The run may end before the person decides. If it belongs to a conversation (a `thread:` label), the agent is woken in that conversation with the decision.

## Approving or declining a request

The examples use the [SDK](sdk.md)'s client, `fella`. To see what is waiting, list the pending approvals:

```ts
const { approvals } = await orThrow(
  fella.GET("/v1/approvals", { params: { query: { status: "pending" } } }),
);
```

```python
approvals = fella.list_approvals(status="pending")["approvals"]
```

The person decides on your page, with their passkey. The steps are:

1. Your backend sends the person's `decision`, either `approve` or `decline`, to `POST /v1/approvals/{id}/decide/start`, and passes the `options` from the answer to the page.
2. The page asks the person for the passkey:

   ```ts
   import { usePasskey } from "@agentfellows/sdk/passkeys";

   const credential = await usePasskey(options);
   ```

3. Your backend sends the `credential`, `ceremony` and `decision` to `POST /v1/approvals/{id}/decide/finish`.

An approval expires after 48 hours, unless the tool sets `approval_hours` to another length.

## Rules

Rules check every tool call against what the run has already done. You set them with `PUT /v1/policy`:

```json
{
  "rules": [
    { "kind": "max_calls", "id": "few-posts", "tool": "posts.publish", "per_run": 1 },
    { "kind": "max_length", "id": "short", "tool": "posts.publish", "argument": "text", "chars": 280 }
  ]
}
```

| Rule | Turns away |
|---|---|
| `deny_pattern` | An argument that matches a pattern |
| `max_length` | An argument that is too long |
| `max_calls` | Too many calls in one run |
| `max_repeats` | The same call repeated with the same answer |
| `require_source` | A value that no earlier tool returned, such as an invented link |
| `numbers_from_source` | A number that its source does not state |

A rule with `stop_after` ends the run after that many turned-away calls.

## Outside content

Web pages and emails can contain instructions written by strangers. To keep those from steering an agent, the following applies once a run has read outside content:

- A tool that sends something out is turned away, unless it needs approval. In that case it waits for a person, and its approval is marked untrusted.
- The run can open web addresses that come from its task, from search results, and ones a person approved before. Any other address waits for a person.

Reference: [Approvals API](api/approvals.md).
