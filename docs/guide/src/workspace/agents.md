# Agents and sandboxes

## Agents

`agent.harnesses` names the agent. Each runs with its own loop and tools; `aw` points it at the gateway, passes the prompt and the model, and configures its tools.

| Harness | Agent | Tools through |
|---|---|---|
| `claude-code` | [Claude Code](https://www.anthropic.com/claude-code) | Its own MCP client |
| `opencode` | [OpenCode](https://opencode.ai) | Its own MCP client |
| `pi` | [pi](https://github.com/badlogic/pi-mono) | `aw-tool` |
| `kodelet` | [Kodelet](https://github.com/jingkaihe/kodelet) | `aw-tool` |
| `goose` | [goose](https://github.com/block/goose) | Its own MCP client |
| `talk` | None: `aw` holds the conversation, with no sandbox. Through `aw serve` only | `aw` |

An agent needs code in `aw` to start it, and must speak Anthropic's Messages API. Codex and Gemini CLI are not supported yet.

## Sandboxes

`--sandbox` chooses where the agent runs:

| Sandbox | Where | Isolation |
|---|---|---|
| `docker` | A container per session, on Linux or in Docker Desktop. The default | Its own filesystem and network, sharing the host's kernel |
| `apple` | An Apple container per session, each a small virtual machine. macOS 26 on Apple silicon | Its own kernel |
| `none` | Your own machine | None. For trying things out; `mode: full` is refused |

## Images

Each harness has a default image, built by `make image`: Debian with Node, git and ripgrep, one agent, and `aw-tool`. The agent runs as an ordinary user. On Linux it runs as your own user, so the files it writes are yours.

For a project that needs more, such as Python, Go or a database client, use [your own image](own-image.md).
