# Tools and approvals

Add tools with `POST /v1/tools` (the app's key needs `agents:write`), then list their names in the agent's `tools`. The server checks every call against the project's rules, records it, and makes it, turns it away, or holds it for a person.

## The app's own tools (webhooks)

```ts
{
  name: "refunds.issue",              // service.verb
  kind: "webhook",
  url: "http://127.0.0.1:3001/tools/refunds.issue",
  description: "Refunds an order. A person approves it first.",
  input_schema: { type: "object", properties: { order_id: { type: "string" }, amount: { type: "number" } }, required: ["order_id", "amount"], additionalProperties: false },
  needs_approval: true,               // waits for a person's passkey in the console
  sends: true,                        // it acts outside the project
}
```

The server posts each call to `url` as JSON, `{ tool, arguments, run_id, approval_id?, approved_by? }`, signed in the `Fella-Signature` header with the project's webhook secret (`POST /v1/webhook-secret`, answered once). Check it with `verifyWebhook(secret, header, body)` on the body exactly as it arrived, before acting. A tool that needs approval is called only after a person approved it. Answer with the tool's result as JSON.

## Connectors

Outside services described as data, such as `web.search` (Brave Search). Add one by name, `{ name: "web.search", kind: "connector" }`. Its key is given once by a person on the console's Connections page and kept by the broker: agents and the app never see it.

## MCP servers

Any remote MCP server, such as GitHub's at `https://api.githubcopilot.com/mcp/`. **A person adds it** on the console's Tools page ("Add an MCP server"), with a sign-in page or a key in a header (for GitHub, `Authorization: Bearer` with a fine-grained token limited to the repositories the agent needs). The key stays with the broker. Each tool starts off; the person turns on the ones the agent needs.

Then list the turned-on tools by name in the agent's `tools` (`GET /v1/tools` shows their names), and make the ones that change something wait for a person:

```ts
await orThrow(fella.PUT("/v1/tools/{name}", { params: { path: { name } }, body: { ...tool, needs_approval: true, sends: true } }));
```

Tell the user which server to add and which tools to turn on; never ask them to paste a key to you.

## What waits for a person

- **Approve before acting:** any tool that pays, sends, publishes, merges, deletes or writes outside gets `needs_approval: true`.
- **Outside content:** once a run has read web pages, emails, logs or other outside content, a tool with `sends: true` is turned away unless it needs approval. So every sending tool of an agent that reads outside content needs approval.
- **Decided in the console,** by a person with their passkey. Approvals cannot be decided with the app's key, and the app must not try.
- **Rules** (`PUT /v1/policy`) can also limit calls: `max_calls` per run, `max_length` of an argument, `deny_pattern`, `require_source`.
