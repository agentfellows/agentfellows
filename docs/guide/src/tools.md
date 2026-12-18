# Tools & MCP

An agent's settings list the tools it can call. The server checks each call against the project's rules and records it. Then it makes the call, refuses it or holds it for a person.

## Kinds of tool

- **Webhook:** a tool in your application. The server posts each call to your address, with a signature you can check.
- **Connector:** an action on an outside service. The broker makes the call with the project's key.
- **MCP:** a tool of an MCP server. A person adds the server and turns on each tool.

## Add a tool

The examples use the [SDK](sdk.md)'s client, `fella`. This webhook publishes a post, and needs approval:

```ts
await orThrow(
  fella.POST("/v1/tools", {
    body: {
      name: "posts.publish",
      kind: "webhook",
      url: "http://127.0.0.1:18998/tools/publish",
      description: "Publish a post.",
      input_schema: {
        type: "object",
        properties: { text: { type: "string" } },
        required: ["text"],
      },
      needs_approval: true,
      sends: true,
    },
  }),
);
```

```python
fella.add_tool(
    name="posts.publish",
    kind="webhook",
    url="http://127.0.0.1:18998/tools/publish",
    description="Publish a post.",
    input_schema={
        "type": "object",
        "properties": {"text": {"type": "string"}},
        "required": ["text"],
    },
    needs_approval=True,
    sends=True,
)
```

Add its name to an agent's `tools`. If your application runs on the server's machine or a private network, list its address in [`FELLA_PRIVATE_ADDRESSES`](settings.md).

Your application checks each call with [`verifyWebhook`](sdk.md#check-a-webhook).

Mark a tool with `outside` when it reads outside content, and with `sends` when it sends something out.

To add an MCP server, a signed-in person uses `POST /v1/mcp-servers`, signs in to it, and turns on the tools you need.

A server may keep some tools for screens of its own, which MCP Apps marks with a `visibility` that lacks `model`. Those tools are not listed, so no agent can be given them.

Some servers take a key in a header instead of a sign-in page, such as `X-API-Key` or `Authorization: Bearer ...`. Add one with `sign_in` set to `header` and each header's whole value:

```json
{ "name": "desk", "url": "https://mcp.desk.example/mcp", "title": "Desk",
  "client_name": "Your app", "sign_in": "header",
  "headers": { "X-API-Key": "..." } }
```

The broker keeps each value and sends it to that server alone. Agents never see it, and answers and the audit log never hold it. The server's tools are listed at once, each off until you turn it on. When the server refuses a key, its sign-in is marked as stopped working and people are told. Give the value again with `PUT /v1/mcp-servers/{name}/secrets/{header}`. A plugin's server whose headers carry keys is added the same way, from the plugin, with a value for each.

## Example

The [news desk](https://github.com/agentfellows/agentfellows/tree/main/examples/news-desk) has an agent that searches the web and drafts posts. A person approves each post with a passkey before it is published. Its README explains how to run it.

Tools need a model that supports them well. The news desk uses `qwen3.5:9b`.

Reference: [Tools & MCP API](api/tools.md).
