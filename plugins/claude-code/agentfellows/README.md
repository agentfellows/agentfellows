# agentfellows, a plugin for Claude Code

It teaches Claude Code how to build an agent app on [AgentFellows](https://agentfellows.dev), the open-source backend for AI agents ([RFC 0004](../../../docs/rfcs/0004-a-builder-plugin-for-coding-agents.md)).

```
/plugin install agentfellows --marketplace agentfellows/agentfellows
```

- **`/agentfellows:new-app [idea]`** asks a few questions with options (what the agent does, the page, the server, its tools, what waits for a person), then builds the app, runs it once for real, checks its page, and says how to start it.
- **`/agentfellows:new-agent [idea or file]`** makes one agent with its settings, from your description or an agent file (settings at the top, instructions below), with `fella agents add`. Change it in the console at any time afterwards.
- **The skill `build-agent-app`** is used whenever you ask for an agent app, also without the command. It is plain Markdown, so other coding agents can read it too.
- **Templates** in `skills/build-agent-app/templates/`: a server in TypeScript or Python, a React page, a plain page. CI type-checks them against the SDKs in [`../check`](../check).

[Build with a coding agent](https://agentfellows.dev/docs/coding-agents.html) shows it step by step.
