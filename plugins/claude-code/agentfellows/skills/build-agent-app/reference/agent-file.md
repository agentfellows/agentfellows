# Making an agent from a description or a file

An agent is made from an *agent file* with one command, `fella agents add`. Each later change of its settings is a new revision, so a person can change anything in the console afterwards, and go back.

## An agent file

A Markdown file: its settings between `---` lines at the top, then its instructions. Only `name` is needed; the rest falls back as the table says.

```markdown
---
name: On-call
about: Fixes bugs reported in GitHub issues and opens a pull request a person approves.
harness: claude-code
model: claude-sonnet-5-5
daily_budget_usd: 2
run_minutes: 15
tools:
  - gh.issue_read
  - gh.get_file_contents
  - gh.create_branch
  - gh.push_files
  - gh.create_pull_request
---

You are an on-call engineer for a small checkout service ...
```

| Setting | What it is | When it is not given |
|---|---|---|
| `name` | The agent's name | Needed |
| `about` | One line of what it is for | Left out |
| `harness` | `talk`, `claude-code`, `opencode` or `pi` | The server's default |
| `model` | The model | The system's `FELLA_MODEL` |
| `profile` | The provider profile's name | The project's only profile; with several, name one |
| `daily_budget_usd` | What it may spend a day | `2` |
| `run_minutes` | A run's time limit | `15` |
| `tools` | The tools it may use, a `- name` line each | None |
| `hosts` | Hosts a sandboxed agent may reach, a `- host` line each | None |
| The body | Its instructions | Needed |

The settings are a small part of YAML: `key: value` lines, and lists as `- item` lines under their key.

## Making it

```sh
fella agents add FILE -c DIR/fella.toml
```

`DIR` is the system's folder, where `fella init` wrote `fella.toml` and `app.env`. `fella` reads the server's address and key from there, so they never pass through you. The command checks every tool is in the project's catalog, makes the agent, gives it its settings, and prints its console page.

- **`--update`** gives an agent of the same name these settings as a new revision. Without it, an existing agent is left as it is.
- **`--profile NAME`** chooses the provider profile when the project has several.
- **`--json`** prints the agent and its settings.

A refusal says what to fix: a tool not in the catalog, an unknown setting and its line, or a name that is taken.

## What a person does, never you

- **Switching on an MCP server's tools,** and adding the server or a connection with its key: in the console, on the Tools and Connections pages.
- **Deciding approvals,** with their passkey, on the Approvals page.
- **Making a sandboxed agent reach more hosts,** when the instructions need it: say which hosts and why, and let them add them to the file or the agent's settings.
