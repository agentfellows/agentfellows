# Give agents tools

Tools are how agents act: publishing a post, searching the web, opening a ticket. An agent's settings list the tools it can call. The server checks each call against the project's rules and records it, then makes the call, turns it away, or holds it for a person to approve.

## Before you start

You'll need the [SDK](sdk.md)'s client, `fella`, with a key that has the scope `agents:write`. A webhook tool also needs a webhook secret, from `POST /v1/webhook-secret`, so your application can check that each call came from the server.

## Choose a kind of tool

| Kind | Where the tool lives | Who makes the call |
|---|---|---|
| `webhook` | In your application | The server posts each call to your address, signed |
| `connector` | On an outside service, such as `web.search` | The [credential broker](credentials.md), with the project's key |
| MCP | On an MCP server a person adds | The server, after a person signs in and turns each tool on |
| `library` | In the server itself, such as `memory_remember` | The server, on its own records |

## Add a webhook tool

This tool publishes a post from your application, and needs a person's approval for each call:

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

Then add the tool's name to an agent's `tools`. If your application runs on the server's machine or on a private network, list its address in [`FELLA_PRIVATE_ADDRESSES`](settings.md) so the server may reach it.

## Answer the calls in your application

When an agent calls the tool, the server posts the call to its `url` as JSON:

| Field | What it holds |
|---|---|
| `tool` | The tool's name, such as `posts.publish` |
| `arguments` | The agent's arguments, which already fit the tool's `input_schema` |
| `run_id` | The run that made the call |
| `approval_id`, `approved_by` | Set when a person approved the call |

Check the signature with [`verifyWebhook`](sdk.md#check-a-webhook) before you act, then answer with JSON. The answer is what the agent reads, up to 4 MB. Your application has 30 seconds to answer. When it answers with an error, the agent reads the first 300 characters of it, so a short, clear message helps the agent correct itself.

## Mark what a tool does

Three settings tell the server how careful to be with a tool:

- **`needs_approval`** holds each call until a person approves it, as [Require approval](approvals.md) shows. `approval_hours` sets how long it waits, 48 hours by default.
- **`sends`** marks a tool that sends something out of the project, as posting or emailing does. Once a run has read outside content, it can call such a tool only through a person's approval.
- **`outside`** marks a tool that reads outside content, such as web pages or emails.

A connector tool takes these from its service's description, and you can make one need approval, never the opposite.

## Add an MCP server

To add an MCP server, a signed-in person uses `POST /v1/mcp-servers`, signs in to the server, and turns on the tools you need. A server may keep some tools for screens of its own. MCP Apps marks these with a `visibility` that lacks `model`. Such tools aren't listed, so no agent can be given them.

### The addresses an agent may hear after an approval

When a person approves a call of one of a server's tools, the agent is told a few plain facts from the answer, such as the number of the pull request it just opened. It hears numbers, yes-or-no values and short IDs. It also hears addresses, but only on hosts you have allowed, because an address in an agent's task is one it may open. Every sentence in the answer stays out, since a stranger may have written it.

A server added by its address starts with its own host. A server that answers with links on another host needs that host added: GitHub's server lives at `api.githubcopilot.com` and answers with addresses on `github.com`, so add `github.com`. A person with a passkey session changes the list on the server's page in the console, or with `PUT /v1/mcp-servers/{name}/fact-hosts`. An API key cannot, since the list says where an agent may be sent. A server that is a program starts with no hosts.

### A server that takes a key in a header

Some servers take a key in a header instead of using a sign-in page, such as `X-API-Key` or `Authorization: Bearer ...`. To add one, set `sign_in` to `header` and give each header's whole value:

```json
{
  "name": "desk",
  "url": "https://mcp.desk.example/mcp",
  "title": "Desk",
  "client_name": "Your app",
  "sign_in": "header",
  "headers": { "X-API-Key": "..." }
}
```

What happens next:

- **The key stays with the broker.** It is sent to that server only. Agents never see it, and it doesn't appear in answers or in the audit log.
- **The tools start off.** The server's tools are listed right away, each one off until you turn it on.
- **A refused key is reported.** When the server turns a key away, its sign-in is marked as no longer working and people are told. You can give the value again with `PUT /v1/mcp-servers/{name}/secrets/{header}`.
- **Plugins work the same way.** A plugin's server whose headers carry keys is added from the plugin, with a value for each.

## Try it: the news desk

The [news desk](https://github.com/agentfellows/agentfellows/tree/main/examples/news-desk) has an agent that searches the web and drafts posts. A person approves each post with a passkey before it is published. Its README explains how to run it.

Tools work best with a model that supports them well. The news desk uses `qwen3.5:9b`.

## Next steps

- Connect a service from its API description with [your own services](own-services.md).
- Teach agents how to use their tools with [skills](skills.md).
- Check calls against rules with [Require approval](approvals.md#check-tool-calls-with-rules).

Reference: [Tools & MCP API](api/tools.md).
