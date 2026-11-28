# RFC 0051: An MCP server's screens

**Status:** Proposed, 2026-11-27. Builds on [RFC 0013](0013-connectors-as-data.md) (MCP servers as connectors), [RFC 0018](0018-mcp-servers-that-are-programs.md) (MCP servers that are programs) and [RFC 0009](0009-connections-application-calls-and-provider-keys.md) (application calls).

## Summary

An MCP server can now ship screens with its tools: MCP Apps, the first official MCP extension, stable since 2026-01-26. A tool names an HTML view, a `ui://` resource the server serves, and the application shows that view to a person in a sandboxed frame; the view may call some of the server's tools. The server reads none of this today. The MCP client lists a server's tools without their `_meta`, and cannot read a resource, so an application built on AgentFellows cannot show an MCP server's screens.

This RFC lets it. The server keeps each tool's view and who may call the tool, hands an application a view's HTML when it asks, and lets a view's tool calls through as application calls with one rule added. Showing the view is the application's work: the server never renders HTML.

## Why

A project's people connect MCP servers whose screens say more than text: an issue board, a chart, a draft to check before it is sent. Clients from several vendors now host MCP Apps, so servers increasingly ship them. An application should be able to show them without speaking to the MCP server itself, which would mean holding its keys. Keys stay with the broker.

## Design

1. **Tools keep their view.** The client reads a tool's `_meta.ui`: `resourceUri` (a `ui://` address) and `visibility`, a list of `model` and `app`, both when absent. The older flat `_meta["ui/resourceUri"]` is read too, as the standard asks for now. The catalog keeps both on the tool's row (the next schema version).
2. **Who may call a tool.** A tool whose `visibility` lacks `model` is never given to an agent: it is not in any run's tool list, and an agent that names it is refused. A tool whose `visibility` lacks `app` cannot be called from a view.
3. **Reading a view.** `GET /v1/connections/{name}/views?uri=ui://…`, scope `connectors:call`, reads the resource through the broker with `resources/read`, as a tool call is made, with a grant for the call. It answers `{uri, mimeType, text, meta}`, where `meta` is the resource's `_meta.ui`: `csp` (`connectDomains`, `resourceDomains`, `frameDomains`, `baseUriDomains`), `permissions`, `domain` and `prefersBorder`, passed on as they are.
   - The answer is refused unless the address starts with `ui://`, a tool of the connection names it, and the `mimeType` is `text/html;profile=mcp-app`.
   - It is also refused when the document is larger than 2 MB.
   - The server keeps the last answer for each address for an hour, so a page that opens often does not ask the MCP server each time.
   - A program server's views are read the same way, through the broker, under its sandbox profile.
4. **A view's calls.** A view calls a tool through the application, which sends it as an application call, `POST /v1/connections/{name}/calls`, with `from_view` set to the view's address. The server checks the call as it checks any application call (RFC 0009), and adds two rules:
   - The tool's `visibility` must include `app`.
   - The tool must belong to the same connection as the view. A view never reaches another server's tools.
   A tool only a view may call, with `visibility` of `app` alone, still needs a person to have put it on the connection's application actions, as every application call does.
5. **Recorded.** A view read is `connector.view_read` in the audit chain, with the connection and the address, never the document. A view's call is `connector.called` as before, with `from_view`.
6. **Listed.** `GET /v1/mcp-servers` and the catalog's tools give each tool's `view` (its address) and `visibility`, so an application can say which tools have a screen before anyone opens one.

## What the application does

The server hands over HTML and checks calls; it does not decide how a screen is shown. The standard asks the application to:

- run the view in a sandboxed frame on an origin of its own, inside a second frame that keeps its content policy;
- build that policy from `meta.csp`, allowing no address the view did not declare;
- speak to the view by JSON-RPC over postMessage (`ui/initialize`, the tool's input and result, `tools/call`, `ui/open-link`);
- send each `tools/call` to the server as above.

`examples/` gains a small page showing an MCP server's view this way.

## Not in this RFC

- Showing a view to an agent. Views are for people.
- A view's own `ui/message` and `ui/update-model-context`, which feed a conversation. They are the application's, since the server keeps no screen open.
- Prefetching views when tools are listed. Views are read on demand and kept for an hour.

## Open questions

1. **The client's capability.** Should the client advertise MCP Apps support in `initialize`? A server that checks for it would then include `_meta.ui` only for clients that show screens. The standard's wording on this is to be confirmed while building.
2. **Where the view's origin lives.** A view needs an origin of its own, which the application serves. Should the server help by serving a fixed sandbox page an application can frame, or is that always the application's?

## Steps

1. The client: `_meta.ui` on tools and `resources/read`, with tests against a recorded MCP server that has a view.
2. The catalog and the run's tool list: `view` and `visibility` kept (the next schema version), tools without `model` left out of runs.
3. `GET /v1/connections/{name}/views`, the checks, the hour's keeping, `connector.view_read`.
4. `from_view` on application calls, with its two rules.
5. The SDK and the example page.
