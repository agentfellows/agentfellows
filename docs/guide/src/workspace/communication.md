# How the agent communicates

The agent talks to four things: the model, your application's tools, the internet and, through `aw`, your application. Each path goes through a part outside the sandbox that decides whether it is allowed.

## With the model

The harness is told the model is at the edge, and is given the session token as its API key:

```text
ANTHROPIC_BASE_URL=http://edge:8080
ANTHROPIC_API_KEY=<session token>
```

```text
 agent                  edge :8080         gateway            model
 ─────                  ──────────         ───────            ─────
 POST /v1/messages ───► adds the edge ───► secret and token ok?
 key: session token     secret             budget left?
                                           clock running?
                                           model allowed?
                                           adds your key ───► runs it
                                           prices the reply ◄─ reply
 ◄──────────────────────────────────────── reply
```

The gateway speaks Anthropic's Messages API, so the model can be Anthropic's or any service with the same API, such as Ollama.

## With your application's tools

Your application's tools are MCP servers, named in the session file. Claude Code and OpenCode call them with their own MCP clients; pi and Kodelet with `aw-tool`, a command in the sandbox:

```sh
aw-tool company greet '{"name":"Ada"}'
```

```text
 agent ──► edge /tools/company/mcp ──► gateway ──► your MCP server
           session token                 checks the token and the service,
                                         adds the service's own token
                                         and the session's ID
```

The agent never holds the token your service checks; the gateway adds it. Each call is recorded as `tool.request`, without its arguments or result.

## With the internet

Everything else goes through the edge's proxy, at `HTTPS_PROXY=http://edge:3128`:

| The agent connects to | Result |
|---|---|
| A host in `network.allow` | Allowed, and recorded |
| Any other host | Refused with 403, and recorded |
| An IP address, a private address, the host machine | Always refused |
| Anything, ignoring the proxy | No route: the sandbox's network leads only to the edge |

## With your application

The agent does not talk to your application directly. Your application talks to `aw serve`: it creates a session with a session file and a prompt, follows its events as they are written, reads the output and can end it early. See [For applications](serve.md).

## Talk sessions

The `talk` harness has no agent program and no sandbox. `aw` holds the conversation itself, sends it to the model through the gateway, and calls the session's tools. It is for an agent that only talks and uses tools, and is available through `aw serve`.
