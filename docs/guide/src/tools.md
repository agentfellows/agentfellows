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

## Example

The [news desk](https://github.com/agentfellows/agentfellows/tree/main/examples/news-desk) has an agent that searches the web and drafts posts. A person approves each post with a passkey before it is published. Its README explains how to run it.

Tools need a model that supports them well. The news desk uses `qwen3.5:9b`.

Reference: [Tools & MCP API](api/tools.md).
