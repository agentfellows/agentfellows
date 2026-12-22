---
description: Build a new agent app on AgentFellows. Asks a few questions with options, then builds, runs and checks it.
argument-hint: "[what the agent should do]"
---

Build a new agent app on AgentFellows with the `build-agent-app` skill. Read the skill first and follow it.

The user's idea, if they gave one: $ARGUMENTS

Before writing anything:

1. Find the system's `app.env` as the skill says, and check that the system is up.
2. Ask the user, with the AskUserQuestion tool, the questions below that their idea does not already answer. Offer the options shown, the recommended one first, and keep each question short.
   - **What the agent does:** a chat helper; a support desk (looks up orders, drafts replies, refunds wait for a person); an on-call helper (reads a failed CI run, tries a fix in its sandbox, opens a pull request a person approves); or their own words.
   - **The page:** React with Vite (recommended); a plain page; none.
   - **The server:** TypeScript on Node (recommended); Python.
   - **Its tools:** the app's own tools (recommended for a support desk); GitHub through its MCP server (recommended for an on-call helper); web search; none.
   - **What waits for a person:** every action that changes something outside (recommended); a list they give.
3. Say the plan in a few lines: the agent, its harness, its tools, what waits for approval, and the files you will write. Then build without asking again.

Then build it from the skill's templates, work through its checklist, and finish with how to start the app, what to try first, and where to watch and approve in the console. If the app needs something only a person can do, such as adding an MCP server with its key or setting up a model provider, say exactly what to do in the console, and never ask for a key.
