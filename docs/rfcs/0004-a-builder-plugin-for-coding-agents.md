# RFC 0004: A builder plugin for coding agents

- **Status:** Accepted, 2026-12-22: each open question as recommended
- **Date:** 2026-12-22

## Summary

Many people will build their first agent app on AgentFellows by asking a coding agent such as Claude Code to write it. This RFC gives coding agents what they need to do that well: a Claude Code plugin, `agentfellows`, with a skill that knows how an AgentFellows app is put together and a command, `/agentfellows:new-app`, that asks a few questions with options and then builds, runs and checks the app. A docs page, "Build with a coding agent", shows how to install and use it.

It also picks the app the demo video builds with it: an on-call helper that looks into a failed CI run on GitHub, tries a fix in its sandbox, and opens a pull request once a person approves it with their passkey.

## Why

A dry run of the demo on 2026-12-22, from `brew install` to the console, showed four things:

- **The prompt had to carry everything.** To get a working app, the prompt named the settings file, the SDK, an example to follow, where the key must stay and what the page should show. On screen it was a long paragraph, and a viewer could not tell what mattered.
- **The coding agent guessed the SDK.** Claude Code's web fetch gave it a summary of the example and not the code, so in one take it wrote the calls from that summary and said they might not match. A skill that carries the patterns removes the guessing.
- **It did not check the page.** One build left a blank page, because nothing told the agent to open it in a browser. A checklist in the skill does.
- **A chat page does not show why AgentFellows exists.** Any chat tool answers questions. What AgentFellows adds is an agent that works in a sandbox, uses your services through keys it never sees, waits for a person before it acts, and is watched and audited in the console. The demo app should show that.

## Design

### The plugin

The plugin lives in the repository at `plugins/claude-code/agentfellows/`, with a marketplace file at the root, `.claude-plugin/marketplace.json`, so anyone installs it with:

```
/plugin marketplace add agentfellows/agentfellows
/plugin install agentfellows@agentfellows
```

It holds:

- **A skill, `build-agent-app`.** Plain Markdown with reference files, so any coding agent can also be pointed at the folder. It says:
  - where a system's settings are (`app.env`: the address, the key file, the model) and that the key stays on the app's server, never in a page;
  - how to make an agent with the SDK: a profile, the settings, a harness (`talk` for an agent that only talks and uses tools, a sandbox harness such as `claude-code` when it must run code);
  - how to give it tools: the app's own webhook tools, a connector, or an MCP server, and how to make a tool wait for a person's approval;
  - how to start a run, follow it, and show its answer and its approvals;
  - and a checklist before saying it is done: install, start the server, one real run, and the page opened in a headless browser with no errors.
- **Templates** the skill copies and fills in: a small server in TypeScript and one in Python, a React page made with Vite, and a plain page. They are the same code as `examples/`, kept correct by a CI job that type-checks them against the SDK.
- **A command, `/agentfellows:new-app`.** It asks, each with options and a recommended default:
  - what the agent does: a chat helper, a support desk, an on-call helper, or your own words;
  - the page: React with Vite, a plain page, or none;
  - the server: TypeScript or Python;
  - its tools: none, the app's own, GitHub through its MCP server, or another MCP server;
  - which actions wait for a person.

  Then it builds the app with the skill, runs the checklist, and says how to start it.

`fella init`'s closing message points to the docs page, so a person who has just made a system learns the plugin exists.

### The demo app: an on-call helper

The page lists a repository's recent failed CI runs. "Look into it" starts a run of the agent, which:

1. reads the failed run and its job's log through GitHub's MCP server;
2. clones the repository into its sandbox, reproduces the failure, makes a fix and runs the tests again, with the guarded shell judging its commands;
3. asks to push the fix to a branch named `oncall/...` and to open a pull request.

Both wait in the console. A CI log is outside content, and once a run has read outside content, a tool that sends something out is turned away unless it needs approval, so both writes need one. A person reads the agent's reasoning and the diff, approves the two requests with their passkey, and the pull request opens. The page shows its link, and the console shows the run, its cost, the commands judged and the approval in the audit log.

It uses a small public repository made for the demo, with one failing test. The agent's model is Claude Sonnet 5.5, given to the system once. The GitHub token is a fine-grained one, limited to that repository, given in the console and kept by the broker: it never reaches the sandbox, the page or the screen.

### The new video

What the dry run's viewers would need, from the owner's review:

- Each command typed after `fella init` is held for a moment and highlighted with a short label saying what it does, so nobody has to pause the video.
- Before the coding agent starts, a card lists what we want: an on-call helper, a React page, the key kept on the server. Then the viewer sees one short command, `/agentfellows:new-app`, and the options picked.
- Once the coding agent is working, its feed shows for a few seconds, fades, and the video moves on to the finished app.

## Steps

1. The plugin: the skill, the templates with their CI check, the command, the marketplace file, the docs page and the line in `fella init`.
2. The demo repository with its failing test, and the on-call helper built with the plugin in a dry run. The dry run also confirms that a sandbox can clone a public repository and install its test tools.
3. The video, recorded again with the changes above.

## Open questions

1. **Where the plugin lives.** Recommended: in this repository, so it changes with the SDK and is released with it. A repository of its own is the other choice.
2. **Other coding agents.** Recommended: Claude Code first, with the skill written so OpenCode, Codex and others can read the same folder; a Tuff pack later.
3. **How the two approvals look.** Both writes must wait for a person, as above. Recommended: keep the two requests, the push and the pull request, decided one after the other in the console; the video shows both. The other choice is one tool of the app's own, "propose a fix", that does both once approved, but then the app holds a GitHub token itself instead of the broker.
4. **The demo repository.** Recommended: a public repository in the `agentfellows` organization, `oncall-demo`, with a fine-grained token the owner makes for it.
