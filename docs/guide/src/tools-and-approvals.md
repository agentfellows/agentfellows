# Tools and approvals

An agent can call only the tools in its settings, and every call goes through the server. The server checks the call against the project's rules, records it, and then does it, refuses it, or keeps it for a person.

## Kinds of tool

- **Webhook:** your application's own. The server posts the call to your address, signed, so you can check it came from the server.
- **Connector:** an action on an outside service. The broker does it with a key the agent never sees.
- **MCP:** a tool of an MCP server a person added. Each stays off until a person turns it on.

## When a person decides

A tool with `needs_approval` is not done when the agent calls it. The call becomes a proposal, and the agent is told it waits. A person approves or declines it, by default with a passkey. An API key can never approve anything.

If the run belongs to a conversation (a `thread:` label) and has ended by then, the agent is woken in it with what was decided.

## After reading from outside

A web page or an email can carry someone else's instructions. So once a run has read outside content, a tool that sends something out is refused, unless it waits for a person. The proposal is marked untrusted.

## See it work

The [news desk](https://github.com/kannandreams/agentfellows/tree/main/examples/news-desk) is an agent who searches the web and drafts posts. Each is published only when a person approves it with a passkey. Its README says how to run it.

Agents with tools need a model that calls them well: the news desk uses `qwen3.5:9b`.
