---
description: Make an agent on AgentFellows, with its settings, from a description or an agent file. Asks a few questions with options, makes it through the API, and checks it.
argument-hint: "[what the agent should do, or the path of an agent file]"
---

Make an agent on a running AgentFellows system, with the `build-agent-app` skill's [reference/agent-file.md](../skills/build-agent-app/reference/agent-file.md). Read that file first and follow it. Make only the agent: no app, no page, no server.

The user's words, if they gave any: $ARGUMENTS

1. **Find the system.** Find its `app.env` as the skill's step 1 says, and check that the system is up.
2. **Read or plan the agent.**
   - If the user named a file, read it as an agent file: settings at the top, instructions below.
   - Otherwise ask the user, with the AskUserQuestion tool, the questions their words do not answer, the recommended option first: what it does (in their words); its harness (`talk` for an agent that answers and calls tools, recommended unless it must work on files; `claude-code` when it must clone, edit or run code); its tools, from the project's catalog; its daily budget ($2 recommended to start). Then write its instructions from their answers.
3. **Check its tools are in the catalog.** List the catalog as the reference says. A tool that is missing is switched on by a person in the console: say exactly where (Tools, then the server's card, then its switch), and wait. Never add an MCP server or a connection, and never ask for a key.
4. **Say the plan** in a few lines: its name, harness, model, tools and which wait for a person, and its budget. Then make it without asking again.
5. **Make it** with the two calls in the reference. If an agent of that name exists, ask whether to give it these settings as a new revision instead of making a second one.
6. **Check it** by reading it back. Then say where it is in the console (`/agents/ID`, at the server's address with `localhost` in place of `127.0.0.1`), that its settings can be changed there at any time, and how to give it a first task.
