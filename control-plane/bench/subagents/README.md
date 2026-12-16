# Subagents measured

The measurements behind [RFC 0067](../../docs/rfcs/0067-subagents.md) step 4 (who runs an agent's subagents) and [RFC 0068](../../docs/rfcs/0068-subagents-of-other-agents.md) step 3 (helpers): the scripts, and every trial's result, kept or set aside.

## The tasks

Five support desk tasks, each with three independent pieces and one combined result, in `tasks.py`: a briefing from three sources, three tickets triaged, three deliveries traced, a how-to from three pages, and hours added from three teams. A task is done when the runs' tool calls show the combined result saved with the right facts, read from `results/calls.jsonl`.

The desk's tools, in `desk_tools.py`, are webhook tools answered by `desk_hooks.py` from fixed data, outside pages included as fixed copies, so every trial sees the same desk.

Each task is run told to split ("Do each of the three pieces in a subagent of its own, then combine their answers."), or left to the model. A trial is every run from asking to the last one's end: the run, its subagents, and any run a late answer woke. Its time runs from asking to that end; its cost is all of it, read from the server.

## Run it

You need a server with an agent-workspace, an agent to run the trials as, and a profile for its model.

```sh
python3 -I desk_hooks.py 18998 &          # the desk's tools
export FELLA_URL=http://127.0.0.1:7080    # the server
export FELLA_KEY_FILE=/path/to/key        # the project's key, as fella-server init makes it
export BENCH_AGENT=<agent id>             # the agent the trials run as
export BENCH_PROFILE=<profile id>         # the profile its model is reached through
export AW_SESSIONS=/path/to/sessions      # optional: agent-workspace's sessions, to count a harness's own subagents
python3 split.py setup                    # adds the desk's tools to the catalog

# Told to split, twice, on goose and OpenCode with each setting:
DIRECTED=1 RESULTS=mine.jsonl python3 split.py run claude-opus-5-5 \
  goose:server,goose:harness,goose:off,opencode:server,opencode:harness,opencode:off 2
python3 summary.py results/mine.jsonl

# Helpers: the lead hands each piece to Reader, an agent the script makes,
# on another model, optionally through another profile:
BENCH_HELPER_PROFILE=<profile id> DIRECTED=1 RESULTS=mine-helpers.jsonl \
  python3 helpers.py run goose,opencode 2
```

Set the agent's and the helper's runs a day high enough for every trial and its subagents: the project's default of 20 a day stops a helper partway (see `helpers-directed-capped.jsonl`).

## The results

One JSON line a trial: its model, harness, setting (`server`, `harness`, `off`, or `helper`), task and repeat; whether it was done; its time, tokens and cost; how many subagents ran and how each ended; and its first run's id. All ran on 2026-12-16, on agent-workspace `236c923`, Claude models through Anthropic's API and qwen3.5:9b through Ollama 0.35.0 on one machine's GPU.

| File | Trials | What | Server at | Kept |
|---|---|---|---|---|
| `qwen-smoke.jsonl` | 3 | qwen3.5:9b, goose and pi, one task each | `595ac87` | Smoke test only |
| `qwen-natural.jsonl` | 30 | qwen3.5:9b, goose and OpenCode, each setting, left to choose | `595ac87` | Yes |
| `qwen-directed-refused.jsonl` | 60 | qwen3.5:9b, told to split | `595ac87` | **Set aside:** `subagent_run` refused the tool names harnesses show the model, fixed in `32c6981` |
| `qwen-directed.jsonl` | 45 | qwen3.5:9b, told to split, the rerun | `32c6981` | Yes; stopped at 45 of 60: OpenCode's second repeat not run |
| `opus-smoke.jsonl` | 2 | Claude Opus 5.5, goose and OpenCode, `server` | `32c6981` | Smoke test only |
| `opus-directed.jsonl` | 60 | Claude Opus 5.5, goose and OpenCode, each setting, told to split | `32c6981` | Yes: RFC 0067 step 4's table |
| `opus-natural.jsonl` | 30 | Claude Opus 5.5, each setting, left to choose | `32c6981` | Yes |
| `helpers-directed-capped.jsonl` | 20 | Lead on Claude Opus 5.5, helper Reader on Claude Sonnet 5.5, told to hand pieces to Reader | `18155da` | **Set aside:** Reader hit 20 runs a day, 43 of its 60 runs refused |
| `helpers-directed.jsonl` | 20 | The same, Reader at 500 runs a day | `18155da` | Yes: RFC 0068 step 3's table |
| `helpers-natural.jsonl` | 20 | The same lead with Reader, left to choose | `18155da` | Yes |
| `calls.jsonl` | 1,098 calls | Every call of the desk's tools, by run | | The record every trial is checked from |

The Claude trials cost $5.95 together; the local ones nothing but the machine's time.

Read a file with `summary.py`, which prints a table for each model, harness and setting.
