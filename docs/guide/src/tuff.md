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

## Install it

```sh
uv tool install tuffcli
```

Its documentation is at [tuffcli.dev](https://tuffcli.dev), and its code at [github.com/kannandreams/tuff](https://github.com/kannandreams/tuff).

## Use it

| Command | What it does |
|---|---|
| `tuff init` | Sets up Tuff in your repository |
| `tuff add` | Installs a capability |
| `tuff list` | Lists the capabilities installed |
| `tuff check` | Checks the installed capabilities, for CI |
| `tuff pack` | Builds, inspects and verifies a pack of capabilities |

## Use it with AgentFellows

A Tuff pack can be installed into an AgentFellows project as a plugin. Its skills go into the project's skill library, and its MCP servers wait for a person to add them. [Install a plugin](skills.md#install-a-plugin) shows how.

## Next steps

- Install a pack as a plugin with [Give agents skills](skills.md#install-a-plugin).
- Watch the coding agents on your own machine with [agent-top](agent-top.md).
