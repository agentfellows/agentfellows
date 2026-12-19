# Tuff

Tuff manages and governs the capabilities coding agents use: skills, tools, hooks, MCP servers and policies. It works like a package manager for them, with a lock file in your repository.

Tuff is a project of its own, under the MIT License, and it works without AgentFellows.

| It does | How |
|---|---|
| Manages capabilities | From your repository, a Git repository, an OCI registry, its MCP catalog or packs |
| Uses them across harnesses | Writes each one in the format Claude Code, Codex, Cursor and OpenCode read, recorded once in `tuff.lock` |
| Shows drift | Compares the files with what was installed, and fails CI when they differ from what is expected |
| Governs them | Policies set which capabilities can be installed, from which sources, and for which harnesses |
| Ships them with an agent | Packs them into one versioned bundle for the agent's image |

## Install

```sh
uv tool install tuffcli
```

Its documentation is at [tuffcli.dev](https://tuffcli.dev), and its code at [github.com/kannandreams/tuff](https://github.com/kannandreams/tuff).
