# The plain facts of an approved call, with a real model

A check of [RFC 0073](../../docs/rfcs/0073-the-plain-facts-of-an-approved-call.md)'s last exit criterion: a live run where the On-call example agent reports its pull request's address from its wake, with no tool to look it up.

On-call is the bug-fixing agent in the agent-examples repository. It reads a GitHub issue, fixes the code and opens a pull request through GitHub's MCP server, and a person approves its branch, its push and its pull request with a passkey. Before RFC 0073, the agent heard only "approved, and it is done" after each approval, so it carried an extra `gh.list_pull_requests` tool to find what it had made.

## How it was run

On 2026-12-25 on one Mac, on a test system made with `fella init`:

- `fella-server` and `fella-broker` from main at cf0b5e0, and agent-workspace's `aw` from main at 6ae2dce.
- DeepSeek's `deepseek-v4-pro` through its Anthropic-compatible address, on the `claude-code` harness (Claude Code 2.1.346 in its sandbox image).
- GitHub's MCP server at `https://api.githubcopilot.com/mcp/`, named `gh`, with a fine-grained token for agent-examples. Its fact hosts started as `api.githubcopilot.com`, filled in by the migration, and `github.com` was added on the server's page in the console with the new panel.
- On-call from agent-examples' `on-call/agent.md` with `gh.list_pull_requests` taken out: five tools, `gh.issue_read`, `gh.get_file_contents`, `gh.create_branch`, `gh.push_files` and `gh.create_pull_request`, the last three waiting for a person.

`live-run.mjs` signs in as the test system's person with a virtual passkey (`common.mjs`), gives On-call the task in `task.txt` from the agent's page in the console, approves each `gh.` call as it waits, one at a time, and stops when every run after the pull request's approval has ended.

```sh
export AF_BASE=http://localhost:7082 AF_KEY_FILE=/path/to/key AF_CRED=/path/to/credential.json AF_CHROME=/path/to/chrome-headless-shell
node live-run.mjs <agent id>
```

## The results

`results/runs.jsonl` holds the four runs with their tasks and answers, and `results/approvals.jsonl` the three approvals with what GitHub answered. The whole run took two minutes and cost $0.17.

| Run | Woken by | What it heard of the answer | Its answer |
|---|---|---|---|
| 53bf9d66 | the task | | Waiting on approval to create branch `fix/issue-1`. |
| 2e7c6cba | `gh.create_branch` approved | `node_id`, `object.sha`, `object.type`, and 3 more fields left out | Waiting on approval to push the fix and tests. |
| dd5c2fe8 | `gh.push_files` approved | `node_id`, `object.sha`, `object.type`, and 3 more fields left out | Waiting on approval to open the pull request. |
| d552ba2a | `gh.create_pull_request` approved | `id = 6050826744, url = https://github.com/agentfellows/agent-examples/pull/11` | The pull request is done: https://github.com/agentfellows/agent-examples/pull/11, with a summary of the fix. |

The agent named the right pull request from its wake. The fields left out after the branch and the push were `ref`, which holds slashes, and two addresses on `api.github.com`, which is not one of the server's fact hosts.

The pull request held the right fix with two tests, its checks passed, and its commit message carried no co-author trailer. On-call's instructions also ask for none, so this run does not show on its own that agent-workspace's attribution setting (agent-workspace 6ae2dce) removed it. The pull request and the issue were closed after the check.
