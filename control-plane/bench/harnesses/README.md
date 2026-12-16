# goose and OpenCode compared

The measurement behind [RFC 0026](../../docs/rfcs/0026-the-harnesses-agents-run-in.md)'s section "goose and OpenCode compared": ten support desk tasks, from one look-up to several steps, on goose and OpenCode with the same local models, each run through the server as an agent runs in production.

`tasks.py` holds the tasks, each with its check, and the desk's nine tools; `desk_hooks.py` answers them from fixed data, its two web pages included, and logs every call to `results/calls.jsonl`. A task is done when its run ended `done` and the calls did the work; an answer alone is not enough.

```sh
python3 -I desk_hooks.py 18998 &
export FELLA_URL=http://127.0.0.1:7080 FELLA_KEY_FILE=/path/to/key
export BENCH_AGENT=<agent id> BENCH_PROFILE=<profile id>
python3 compare.py setup
RESULTS=mine.jsonl python3 compare.py run qwen3.5:9b goose,opencode 2
python3 summary.py results/mine.jsonl
```

## The results

On 2026-12-16, on one Mac, through Ollama 0.35.0 and agent-workspace with `builtins: none`.

| File | Runs | Kept |
|---|---|---|
| `results/smoke.jsonl` | 2 | Smoke test only |
| `results/compare.jsonl` | 60: qwen3.5:9b twice and qwen3:14b once, each of the ten tasks on each harness | Yes: RFC 0026's table |
| `results/calls.jsonl` | every call of the desk's tools, by run | The record each run is checked from |

`python3 summary.py results/compare.jsonl` prints RFC 0026's table, then each task's results and every run that was not done.
