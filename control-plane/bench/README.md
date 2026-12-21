# Measurements

The measurements behind the control plane's RFCs: in each folder the scripts, every trial's result, rounds set aside included, and a README indexing the rounds.

| Folder | What | RFC |
|---|---|---|
| [`harnesses`](harnesses/README.md) | goose and OpenCode on ten support desk tasks | [0026](../docs/rfcs/0026-the-harnesses-agents-run-in.md) |
| [`session-start`](session-start/README.md) | How long each harness takes to its first model request | [0026](../docs/rfcs/0026-the-harnesses-agents-run-in.md) step 5 |
| [`subagents`](subagents/README.md) | Who runs an agent's subagents, and helpers on another model | [0067](../docs/rfcs/0067-subagents.md), [0068](../docs/rfcs/0068-subagents-of-other-agents.md) |
| [`../judge-set`](../judge-set/README.md) | Command judges on 76 commands | [0066](../docs/rfcs/0066-a-guarded-shell.md) |
| [`guarded-shell`](guarded-shell/README.md) | The guarded shell's exit criteria with a real model, on Claude Code and OpenCode | [0066](../docs/rfcs/0066-a-guarded-shell.md) |

The scripts read the server's address, a key file, the agent and the profile from the environment, so they run against any server. None needs more than Python's standard library.
