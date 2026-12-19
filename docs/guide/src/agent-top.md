# agent-top

agent-top is a terminal dashboard for the coding agents running on your machine: htop for local coding agents. It reads the transcripts the harnesses already write and the process table the system already keeps, and shows every Claude Code, Codex, Gemini CLI, OpenCode and Kodelet session in one place.

It is a project of its own, under the MIT License, and works without AgentFellows.

| It shows | How |
|---|---|
| Every session, live or recently stopped | One table across harnesses |
| Tokens and cost | Counted from each harness's transcript, so they are exact rather than estimated |
| What it all cost | `agent-top report`, by harness, model, project or day |
| MCP servers left running | One row per server, with orphans flagged |
| Energy and footprint | An estimate per session |

## Install

```sh
brew install kannandreams/tap/agent-top
```

You can also use `cargo binstall agent-top` or `cargo install --locked agent-top`.

Its documentation is at [agenttop.dev](https://agenttop.dev), and its code is at [github.com/kannandreams/agent-top](https://github.com/kannandreams/agent-top).
