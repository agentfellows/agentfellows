# Using agent-lore from an agent harness

`agent-lore mcp` gives any harness that speaks the Model Context Protocol three tools: `memory_remember`, `memory_recall` and `memory_forget`. The server is started with the scope the agent writes to, the scopes it may read, and the trust label for what it writes; the agent cannot change them ([ADR 0002](decisions/0002-the-agent-proposes-the-application-labels.md)).

There are two ways memory reaches an agent:

- **It asks,** with `memory_recall`. This depends on the model thinking to ask.
- **It is given,** with `agent-lore pack`, run before the session by a hook or a script, whose text goes in front of the prompt. This needs no tool call and keeps to a budget of tokens, and the pack is logged.

Use both: the pack for what the task needs at the start, the tools for what comes up along the way.

## OpenCode

In the project's `opencode.json`:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "lore": {
      "type": "local",
      "command": ["agent-lore", "mcp", "--db", "/path/to/memory.db", "--scope", "agent:researcher", "--source", "opencode"],
      "enabled": true
    }
  }
}
```

OpenCode names the tools `lore_memory_remember` and so on.

## Claude Code

```sh
claude mcp add lore -- agent-lore mcp --db ~/.agent-lore/memory.db --scope agent:me --trust trusted
```

`--trust trusted` is for memory you write by talking to the agent yourself. Leave it out when the agent reads web pages, email or other outside content in the same sessions: its records are then marked untrusted, and every pack and recall says so.

## A pack before the session

```sh
PACK=$(agent-lore pack --db memory.db --scope agent:researcher --task "$TASK" --thread "$TICKET" --run "$SESSION")
opencode run "$PACK

$TASK"
```

`agent-lore pack` prints only the pack's text on standard output, nothing when there is nothing to give, and a one-line summary on standard error. `agent-lore pack-of --scope agent:researcher "$SESSION"` shows later exactly which version of which record the session was given.

## Checked on 2026-10-20

OpenCode 1.18.15 with Ollama's `qwen3:14b`, on SQLite:

1. Told a lesson, the agent called `memory_remember`; `agent-lore list` showed it, untrusted, since the server was started without `--trust trusted`.
2. In a new session, asked to check its memory, it called `memory_recall`, got the lesson and followed it. Not asked, it answered without looking: the reason for the pack.
3. With the pack in front of the prompt, it followed the lesson with no tool call, and `pack-of` showed the pack: 64 tokens, the lesson at version 1, marked untrusted.
