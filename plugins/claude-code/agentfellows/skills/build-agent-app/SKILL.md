---
name: build-agent-app
description: Build, extend or debug an application on AgentFellows, the open-source backend for AI agents. Use when the user wants an agent app (a chat helper, a support desk, an on-call helper, any agent with tools or approvals) that runs on an AgentFellows system, or mentions fella, fella-server, app.env, @agentfellows/sdk or the agentfellows Python package.
---

# Build an agent app on AgentFellows

An AgentFellows system runs agents for an application: it keeps the agents, their settings and their keys, runs each task as a **run** (in a sandbox when the agent needs one), calls the agent's **tools**, holds the calls that need a person as **approvals**, and records everything for the **console**. Your application is small: a server that holds the project's key and talks to the system through the SDK, and a page.

Follow these steps in order. Each points to a reference file in this folder; read it when you reach the step.

## 1. Find the system

`fella init DIR` wrote `DIR/app.env`, the only settings an application needs:

| Setting | What it is |
|---|---|
| `FELLA_URL` | The server's API, such as `http://127.0.0.1:7080` |
| `FELLA_KEY_FILE` | A file holding the project's API key (`af_...`) |
| `FELLA_AW_URL` | agent-workspace, where the agents' model is reached |
| `FELLA_MODEL` | The model the system was made with |

Ask the user where `app.env` is if they did not say; `~/my-desk/app.env` is the quickstart's. Check the system is up with `curl -s $FELLA_URL/v1/health`. If it is not, tell the user to run `fella up -c DIR/fella.toml` and stop.

**The key never reaches a page, a log or your answer.** Read it from the file on the server, at start. Start the server with `node --env-file=DIR/app.env` or `uv run --env-file DIR/app.env`, so nothing is copied.

## 2. Plan the agent

Decide with the user, in this order. [reference/agents.md](reference/agents.md) explains each choice.

1. **What it does,** in two or three sentences: this becomes its instructions.
2. **Its harness:** `talk` for an agent that answers and calls tools, with no sandbox; `claude-code` (or `opencode`) when it must work with files, clone a repository or run code in a sandbox.
3. **Its tools:** the app's own (webhook tools), a connector such as `web.search`, or an MCP server such as GitHub's. [reference/tools.md](reference/tools.md).
4. **What waits for a person:** every tool that changes something outside, such as sending, paying, merging or publishing, gets `needs_approval: true` and, when it sends something out, `sends: true`. A person decides it in the console with their passkey. Never build a way around this.

**Only an agent, no app?** When the user wants an agent and not an app around it, such as an on-call helper they give tasks in the console, make it from [reference/agent-file.md](reference/agent-file.md) and skip steps 3 to 5.

## 3. Write the app from the templates

Copy the templates in [templates/](templates/) and fill in the parts marked `FILL IN`. Never write SDK calls from memory: the templates and [reference/sdk.md](reference/sdk.md) hold the real ones.

| Template | Use it for |
|---|---|
| `templates/node-server/server.ts` | The server, in TypeScript on Node 24 (no build step) |
| `templates/python-server/app.py` | The server, in Python with Starlette, when the user prefers Python |
| `templates/react-page/` | A React page with Vite, which calls the server under `/api` |
| `templates/plain-page/index.html` | A page with no build step, served by the server |

The server makes the agent on its first start and finds it again after that, so starting twice changes nothing. It answers the page's `/api` routes and, if the agent has webhook tools, the server's signed calls to `/tools/NAME`.

**Webhook tools on the same machine need one setting.** The system calls only public addresses, and the private ones its owner lists. If the agent has webhook tools, ask the user to add the app's address to the system's `fella.toml`, under `[env]`, and restart it:

```toml
FELLA_PRIVATE_ADDRESSES = "http://localhost:3001"
```

It is the owner's setting, so ask before changing it. Without it, the agent's tool calls fail with an unreachable address.

## 4. Check it before you say it is done

Work through [reference/checklist.md](reference/checklist.md): install, start the server, one real run that ends `done`, the page opened in a headless browser with no errors, and every server you started stopped again. Report what you checked and what you could not.

## 5. Tell the user how to use it

Say how to start it (the exact commands), what to try first, and where to watch it: the console at the server's address with `localhost` in place of `127.0.0.1`. To join the console the first time they run `fella invite "Your name" -c DIR/fella.toml`. Approvals are decided there, with a passkey.
