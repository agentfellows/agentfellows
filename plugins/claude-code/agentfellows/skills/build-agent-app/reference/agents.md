# Agents, harnesses and runs

## An agent

An agent is a **member** of the project (`POST /v1/members` with `kind: "agent"`), in a **group**, with versioned **settings** (`PUT /v1/agents/{id}/settings`; each call is a new revision). The settings that matter most:

| Setting | What to put |
|---|---|
| `instructions` | What it is for and the order it works in, in plain sentences. Name each tool and when to use it. Say that a person decides anything that waits for approval. |
| `profile_id`, `model` | Where its model is. The templates make a profile `Local` pointing at `FELLA_AW_URL` with `key_env: "FELLA_AW_KEY"`, and use `FELLA_MODEL` from `app.env`. The model's own key stays with the system; the app never has it. |
| `harness` | See below. |
| `tools` | The names of the tools it may call. |
| `hosts` | For a sandboxed agent, the hosts it may reach, such as `github.com` or `registry.npmjs.org`. None by default. |
| `daily_budget_usd`, `run_minutes` | Its spend a day and the longest a run may take. |

## The harness

| Harness | Sandbox | Choose it when |
|---|---|---|
| `talk` | None | The agent answers and calls tools: chat, triage, drafting, lookups |
| `claude-code`, `opencode` | Yes, Docker | It must clone a repository, edit files, run tests or scripts |
| `pi`, `kodelet`, `goose` | Yes | The same, with other harnesses |

A sandboxed agent's shell commands are checked by the **guarded shell**: reading and building run, a risky command is judged or held for a person. Claude Code and OpenCode call the project's tools through MCP, as their own tools; pi and Kodelet call them with the shell command `aw-tool project TOOL 'JSON'`, which their instructions must name.

A small local model often fails to call tools. For an agent with tools, suggest a model that handles them well, such as Claude Sonnet, which the system's owner sets up as the quickstart's "API provider" steps show.

## A run

`POST /v1/runs` with `agent_id` and `task` starts one. Follow it with `GET /v1/runs/{id}` until `status` is `ended`:

| Field | Meaning |
|---|---|
| `status` | `queued`, `running` or `ended` |
| `outcome` | Once ended: `done`, `failed`, `cancelled`, ... |
| `reason` | Why it failed or was stopped, in words |
| `answer` | The agent's final answer |
| `cost_usd` | What it cost so far |

A run that called a tool needing approval stays `running` while the approval is `pending` (`GET /v1/approvals?status=pending`, each with its `run_id`, `tool` and `arguments`). The page should say so and link to the console.
