---
description: Make an agent on AgentFellows, with its settings, from a description or an agent file, with one fella command.
argument-hint: "[what the agent should do, or the path of an agent file] [for the system in DIR]"
---

Make an agent on a running AgentFellows system, with the `build-agent-app` skill's [reference/agent-file.md](../skills/build-agent-app/reference/agent-file.md). Read that file first and follow it. Make only the agent: no app, no page, no server.

The user's words, if they gave any: $ARGUMENTS

1. **Find the system's folder,** the one holding `fella.toml` and `app.env`: the one the user named, else ask. Do not open `app.env` or the key file: `fella` reads them.
2. **Have an agent file.**
   - If the user named one, use it as it is.
   - Otherwise ask the user, with the AskUserQuestion tool, the questions their words do not answer, the recommended option first: what it does (in their words); its harness (`talk` for an agent that answers and calls tools, recommended unless it must work on files; `claude-code` when it must clone, edit or run code); its tools; its daily budget ($2 recommended to start). Then write the file, `agents/NAME.md` unless they say where, with its instructions written from their answers.
3. **Make it,** with one command, and nothing else:
   ```sh
   fella agents add FILE -c DIR/fella.toml
   ```
   It checks every tool is in the catalog, makes the agent, gives it its settings, and prints its console page.
4. **Read what it says.**
   - Made: say the agent's name and its page, that its settings can be changed there at any time, and how to give it a first task (its page's **Start a run**).
   - A tool not in the catalog: a person switches it on in the console, on the Tools page, under the server's card. Say which, and wait. Never add an MCP server or a connection, and never ask for a key.
   - An agent of that name exists: ask whether to give it these settings as a new revision, then run the command again with `--update`.
   - Anything else: say it as it is, and fix only what it names in the file.
