# Require approval

An agent's action can wait until a person approves it. You mark a tool as needing approval, and each call to it waits as an approval request. A person then approves or declines it, by default with a passkey (a sign-in that uses the device's fingerprint, face or PIN).

## Before you start

You'll need the [SDK](sdk.md)'s client, `fella`, and a person who can sign in with a passkey, as [Manage keys and sign-ins](keys-and-passkeys.md) shows. Approvals are decided by people, so an API key can't approve one. Your application starts the passkey step, and the person finishes it on your page.

## Mark a tool as needing approval

A tool with `needs_approval` set holds every call as an approval request. [Tools & MCP](tools.md) shows how to add a tool with it.

When an agent calls such a tool, the server holds the call and tells the agent that it is waiting. The run may end before the person decides. If it belongs to a conversation (a `thread:` label), the agent is woken in that conversation with the decision.

An approval expires after 48 hours, unless the tool sets `approval_hours` to another length.

### What the agent hears with the decision

When the person approves, the server makes the call and wakes the agent with how it went, so the agent can carry on from where it stopped. What it hears of the answer depends on where the tool's words come from:

- **Your own tools** and other trusted tools give their whole answer.
- **Outside tools,** which include every MCP server's tools, give only the plain facts of their answer: numbers, yes-or-no values, short IDs, and addresses on the hosts you allowed for that server. Every sentence stays out, because a stranger may have written it. For example, after opening a pull request through GitHub's MCP server, the agent hears something like `number = 7, html_url = https://github.com/acme/app/pull/7, state = open`, and the pull request's title and description stay with the person.

The person always sees the whole answer on the approval in the console. [Tools & MCP](tools.md#the-addresses-an-agent-may-hear-after-an-approval) shows how to choose the hosts whose addresses an agent may hear.

## See what is waiting

```ts
const { approvals } = await orThrow(
  fella.GET("/v1/approvals", { params: { query: { status: "pending" } } }),
);
```

```python
approvals = fella.list_approvals(status="pending")["approvals"]
```

## Approve or decline with a passkey

The person decides on your page, with their passkey, in three steps.

1. Your backend starts the decision, with the person's `decision`, either `approve` or `decline`, and passes the `options` from the answer to the page:

   ```ts
   const { ceremony, options } = await orThrow(
     fella.POST("/v1/approvals/{id}/decide/start", {
       params: { path: { id: approvalId } },
       body: { decision: "approve" },
     }),
   );
   ```

   ```python
   started = fella.start_decision(approval_id, decision="approve")
   ceremony, options = started["ceremony"], started["options"]
   ```

2. The page asks the person for the passkey:

   ```ts
   import { usePasskey } from "@agentfellows/sdk/passkeys";

   const credential = await usePasskey(options);
   ```

3. Your backend finishes the decision with the `credential`, the `ceremony` and the same `decision`:

   ```ts
   await orThrow(
     fella.POST("/v1/approvals/{id}/decide/finish", {
       params: { path: { id: approvalId } },
       body: { ceremony, credential, decision: "approve" },
     }),
   );
   ```

   ```python
   fella.finish_decision(
       approval_id, ceremony=ceremony, credential=credential, decision="approve"
   )
   ```

The console's Approvals page does the same for the people in your project, so they can also decide there.

## Check tool calls with rules

Rules check every tool call against what the run has already done, and turn away the calls that break them. You set them with `PUT /v1/policy`:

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

## How outside content is handled

Web pages and emails can contain instructions written by strangers. To keep those from steering an agent, the following applies once a run has read outside content:

- A tool that sends something out is turned away, unless it needs approval. In that case it waits for a person, and its approval is marked untrusted.
- The run can open web addresses that come from its task, from search results, and ones a person approved before. Any other address waits for a person.

## Next steps

- Let agents run shell commands under your rules with [guarded commands](command-rules.md).
- See every decision afterwards in the [audit trail](audit-log.md).

Reference: [Approvals API](api/approvals.md).
