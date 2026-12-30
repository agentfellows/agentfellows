# Build with a coding agent

A coding agent such as Claude Code can write your agent app for you. The `agentfellows` plugin teaches it how an app on AgentFellows is put together: where your system's settings are, the SDK's real calls, how to give an agent tools and which actions should wait for a person. It then builds the app, runs it once for real, opens the page to check it, and tells you how to start it.

## Before you start

- A running system, made with `fella init` as the [quickstart](quickstart.md) shows. The app reads its `app.env`.
- [Claude Code](https://claude.com/claude-code) 2.1.275 or later.
- For an agent with tools, a model that uses tools well, such as Claude Sonnet. Small local models often fail to call them. The quickstart's [API provider](quickstart.md#api-provider) steps show how to set one up.

## Install the plugin

In Claude Code, run:

```
/plugin install agentfellows --marketplace agentfellows/agentfellows
```

It adds a skill, `build-agent-app`, that Claude Code uses whenever you ask for an agent app, and a command, `/agentfellows:new-app`.

## Build an app

Open Claude Code in an empty folder and run the command, with your idea if you have one:

```
/agentfellows:new-app an on-call helper for our CI
```

It asks a few questions, each with options and a recommended answer:

- **What the agent does:** a chat helper, a support desk, an on-call helper, or your own words.
- **The page:** React with Vite, a plain page, or none.
- **The server:** TypeScript on Node, or Python.
- **Its tools:** the app's own, GitHub through its MCP server, web search, or none.
- **What waits for a person:** by default, every action that changes something outside.

Then it says its plan in a few lines and builds the app.

## What it builds

- **A small server** that holds your project's key, makes the agent on its first start, starts runs for the page, and answers the agent's own tools. The key never reaches the page.
- **A page** that sends a task, follows the run, shows the answer and its cost, and says when an action waits for a person, with a link to the console.
- **The agent's settings:** its instructions, its harness (with a sandbox when it must run code), its tools, and approval on every tool that changes something.

## Some things only you can do

The plugin never asks for a key. A few steps are yours:

- **Webhook tools on the same machine.** The server calls only public addresses and the ones you list. Add your app's address to `fella.toml`, under `[env]`, then restart the system:

  ```toml
  FELLA_PRIVATE_ADDRESSES = "http://localhost:3001"
  ```

- **An MCP server, such as GitHub's.** Add it on the console's Tools page with its key, and turn on the tools the agent needs. The key stays with the broker.
- **Approvals.** You decide them in the console, with your passkey. Join it first with `fella invite "Your name"`, in your system's folder.

## Other coding agents

The skill is plain Markdown with templates, in [`plugins/claude-code/agentfellows/skills/build-agent-app`](https://github.com/agentfellows/agentfellows/tree/main/plugins/claude-code/agentfellows/skills/build-agent-app). Any coding agent can read it: point yours at the folder, or copy it where your agent keeps its skills. [`llms-full.txt`](https://agentfellows.dev/llms-full.txt) holds the whole guide in one file.

## Next steps

- Learn how the pieces fit in [Core concepts](concepts.md).
- Write the app by hand, step by step, in the [tutorial](tutorial.md).
- See what an agent may do alone in [Require approval](approvals.md).
