# Session start measured

What [RFC 0026](../../docs/rfcs/0026-the-harnesses-agents-run-in.md) step 5 measures: how long a run takes from being asked for to its harness's first model request, for each harness, with a one-word task ("Reply with the one word: ready.").

`startup.py` asks for N runs of each harness one at a time and reads each run's events: when the sandbox was ready, when the harness started, when its first model request left, how long until that request's usage came back, and the request's size.

```sh
export FELLA_URL=http://127.0.0.1:7080 FELLA_KEY_FILE=/path/to/key BENCH_AGENT=<agent id>
python3 startup.py results/mine.json pi,opencode,claude-code,kodelet,goose 5
```

Set the agent's runs a day above the runs asked for: the project's default of 20 a day stops a round partway.

## The results

Both rounds ran on 2026-12-15 on one Mac, qwen3.5:9b through Ollama 0.35.0, times in seconds from the run being asked for.

| File | Runs | Kept |
|---|---|---|
| `results/four-harnesses.json` | pi, OpenCode, Claude Code and Kodelet, 5 each | pi and OpenCode's first three only: the agent then reached 20 runs a day, and Claude Code's and Kodelet's runs were refused |
| `results/three-harnesses.json` | OpenCode, Claude Code and Kodelet, 5 each, the rerun | Yes |

Medians of the runs that were done:

| Harness | Done | Sandbox ready | Harness started | First model request | Its answer took | Request size |
|---|---|---|---|---|---|---|
| pi | 5/5 | 0.9 s | 0.9 s | 1.3 s | 3.5 s | 5.8 KB |
| OpenCode | 5/5 | 0.7 s | 0.7 s | 1.6 s | 116.6 s | 2.6 KB |
| Claude Code | 5/5 | 0.7 s | 0.7 s | 0.8 s | 0.8 s | 48.9 KB |
| Kodelet | 5/5 | 0.7 s | 0.7 s | 0.9 s | 3.7 s | 15.2 KB |

A harness's first request is not always its task's: Claude Code's first, answered in under a second, is not the one that carries the task. The last two columns compare the harnesses' first requests, not their answers. goose was not measured, and nothing in the cloud: on 2026-12-16 RFC 0026 decided warm sessions, a setting on by default for conversations, without them.
