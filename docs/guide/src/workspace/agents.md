# Agents and sandboxes

## Agents

`agent.harnesses` names the agent. Each agent runs with its own loop and tools, and `aw` points it at the gateway, passes it the prompt and the model, and configures its tools.

| Harness | Agent | Tools through |
|---|---|---|
| `claude-code` | [Claude Code](https://www.anthropic.com/claude-code) | Its own MCP client |
| `opencode` | [OpenCode](https://opencode.ai) | Its own MCP client |
| `pi` | [pi](https://github.com/badlogic/pi-mono) | `aw-tool` |
| `kodelet` | [Kodelet](https://github.com/jingkaihe/kodelet) | `aw-tool` |
| `goose` | [goose](https://github.com/block/goose) | Its own MCP client |
| `talk` | None: `aw` holds the conversation, with no sandbox. Available through `aw serve` only | `aw` |

Each agent needs code in `aw` to start it, and it must speak Anthropic's Messages API. Codex and Gemini CLI aren't supported yet.

## Sandboxes

`--sandbox` chooses where the agent runs:

| Sandbox | Where | Isolation |
|---|---|---|
| `docker` | A container per session, on Linux or in Docker Desktop. This is the default | Its own filesystem and network, sharing the host's kernel |
| `apple` | An Apple container per session, each a small virtual machine. macOS 26 on Apple silicon | Its own kernel |
| `none` | Your own machine | None. This is meant for trying things out, and `mode: full` isn't accepted with it |

## Images

Each harness has a default image, built by `make image`. It is Debian with Node, git and ripgrep, one agent, and `aw-tool`. The agent runs as an ordinary user. On Linux that is your own user, so the files it writes belong to you.

If a project needs more, such as Python, Go or a database client, you can build [your own image](own-image.md).

## Next steps

- Add what your project needs with [your own image](own-image.md).
- Run sessions from your application with [aw serve](serve.md).
