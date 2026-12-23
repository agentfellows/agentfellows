# Making an agent from a description or a file

An agent is made with two calls: it is added as a member, then given its settings. Each later change of settings is a new revision, so a person can change anything in the console afterwards, and go back.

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

| Field | Setting | When it is not given |
|---|---|---|
| `name` | The member's name | Needed |
| `about` | `about`, one line of what it is for | Left out |
| `harness` | `harness`: `talk`, `claude-code`, `opencode`, `pi` | `talk` with no files or code to work on, else `claude-code` |
| `model` | `model` | `FELLA_MODEL` from `app.env` |
| `profile` | The name of a provider profile, turned into `profile_id` | The project's only profile; with several, ask |
| `daily_budget_usd` | `daily_budget_usd` | `2` |
| `run_minutes` | `run_minutes` | `15` |
| `tools` | `tools`, each a name in the catalog | None: `[]` |
| `hosts` | `hosts`, host names a sandboxed agent may reach | None |
| The body | `instructions` | Needed |

## The calls

Load `app.env` into the shell without printing it, and read the key from its file inside each call, so the key never appears in a command's output or in your answer:

```sh
set -a; . DIR/app.env; set +a
auth() { printf 'authorization: Bearer %s' "$(cat "$FELLA_KEY_FILE")"; }
```

1. **The catalog and the profiles,** to check the tools and find `profile_id`:
   ```sh
   curl -sS -H "$(auth)" "$FELLA_URL/v1/tools"      # .tools[].name
   curl -sS -H "$(auth)" "$FELLA_URL/v1/profiles"   # .profiles[] with id and name
   curl -sS -H "$(auth)" "$FELLA_URL/v1/members"    # .members[] of kind agent, to find one by name
   ```
2. **Add the agent:**
   ```sh
   curl -sS -H "$(auth)" -H 'content-type: application/json' \
     -d '{"kind":"agent","name":"On-call"}' "$FELLA_URL/v1/members"   # answers its id
   ```
3. **Give it its settings,** written to a file first so the instructions need no escaping by hand. Build the JSON with a short script (`python3` or `node`) from the agent file, then:
   ```sh
   curl -sS -X PUT -H "$(auth)" -H 'content-type: application/json' \
     --data-binary @settings.json "$FELLA_URL/v1/agents/ID/settings"
   ```
   `settings.json` holds `instructions`, `profile_id`, `model`, `harness`, `daily_budget_usd`, `run_minutes`, `tools`, and `about` and `hosts` when given. Delete it afterwards.
4. **Read it back:** `curl -sS -H "$(auth)" "$FELLA_URL/v1/agents/ID"`, and check the settings are the ones you meant.

A refused call answers an error in words, such as a tool that is not in the catalog: say it to the user as it is, and fix only what it names.

## What a person does, never you

- **Switching on an MCP server's tools,** and adding the server or a connection with its key: in the console, on the Tools and Connections pages.
- **Deciding approvals,** with their passkey, on the Approvals page.
- **Making the agent a sandboxed one that reaches more hosts,** when the instructions need it: say which hosts and why, and let them add them in the agent's settings.
