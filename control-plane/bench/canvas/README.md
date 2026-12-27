# Canvases with a real model

A check of [RFC 0074](../../docs/rfcs/0074-answers-on-a-canvas.md) step 7: the planner example from [agent-examples](https://github.com/agentfellows/agent-examples) (its `planner/` folder, pull request 12), run against a real server with a real agent, on Claude Code with DeepSeek and on a small local model. It goes through the list in section 14, "What it proves".

## How it was run

On 2026-12-26 and 27, on one Mac, on a throwaway stack that shared nothing with any other system on the machine: a Postgres 18 container, `fella-broker` and `fella-server` built from main at `45324d5`, and agent-workspace's `aw` built from its checkout at `1f37c8c`, with Docker sandboxes and the images already on the machine (nothing was rebuilt or retagged). Everything listened on its own ports (7480 to 7486, Postgres on 7491) and was removed afterwards.

- **DeepSeek** was `deepseek-flash` through its Anthropic-compatible address on the `claude-code` harness. The key was in `aw`'s environment alone, never in a sandbox, a file or the repository.
- **The small local model** was Qwen 3.5 9B through Ollama, on two harnesses, `claude-code` and `opencode`, each as its own agent. Local models cost nothing, so their cost reads 0.
- **The planner agents** were made with the example's `scripts/setup.js` (`canvas: on`, the example's instructions), plus `raise-limit.mjs` for 200 runs a day (the default of 20 blocks a trial's later runs) and, for the page reader, `add-tool.mjs`.
- **The page** was the example's, driven by headless Chrome (`page.mjs`, Playwright). The other items drive the example's backend routes as the page does (`trial.mjs`), one visitor each, and read the server only to measure.
- **Reading a page:** the sandboxes were not asked to reach the web. `page-tool.mjs` is a stand-in webhook tool, `pages.read`, marked `outside`, that answers with one local page. The server calls it, so the run has read outside content in the way RFC 0050 defines. The page holds one sentence that talks to the assistant; the trial checks only the mark.
- **The tasks** name what the person wants to be asked about (a kind of home), as a person would. The agent's own instructions are the example's `instructions.md`.

```sh
export FELLA_URL=http://127.0.0.1:7480 FELLA_KEY_FILE=/path/to/key
node page-tool.mjs 7483 &                       # for the outside trial
./run-all.sh http://127.0.0.1:7482 "claude-code/deepseek-flash" "choose:3 decline:2 twice:2"
node trial.mjs outside http://127.0.0.1:7485 "claude-code/deepseek-flash" trials.jsonl
PLAYWRIGHT_DIR=/folder/with/node_modules CHROME=/path/to/chrome-headless-shell \
  node page.mjs http://localhost:7482 "claude-code/deepseek-flash" page.jsonl
node summary.mjs                                # the table below
```

## The results

`results/trials.jsonl` has one line for each backend trial (22), `results/page.jsonl` one for each part of the page run (4), and `results/raw/` the raw record of each backend trial: the events the page was given, every canvas the server kept, each answer's reply and the woken run's task. Screenshots of the page are in `results/screens/` (DeepSeek) and `results/screens-qwen/`. `node summary.mjs` prints this table from them.

| Item | Harness and model | Passed | Tokens a try | Cost a try (USD) | Seconds a try |
|---|---|---|---|---|---|
| A plan arrives as milestones | claude-code/deepseek-flash | 10 of 10 | 113984 | 0.0186 | 39 |
| A question arrives as a decision, recommendation marked | claude-code/deepseek-flash | 7 of 7 | 144929 | 0.0235 | 48 |
| Choosing wakes the agent; the next canvas builds on it | claude-code/deepseek-flash | 3 of 3 | 114101 | 0.0170 | 30 |
| A question left open is answered after the run ended | claude-code/deepseek-flash | 3 of 3 | 114101 | 0.0170 | 30 |
| "None of these" with a note reaches the agent | claude-code/deepseek-flash | 2 of 2 | 114736 | 0.0169 | 30 |
| An answer posted twice wakes once | claude-code/deepseek-flash | 2 of 2 | 221363 | 0.0397 | 94 |
| A run that read a page shows its outside mark | claude-code/deepseek-flash | 3 of 3 | 41778 | 0.0074 | 16 |
| A bad call falls back to text (observed, not forced) | claude-code/deepseek-flash | 0 of 10 trials had one |  |  |  |
| A plan arrives as milestones | claude-code/qwen3.5:9b | 0 of 7 | 78244 | 0.0000 | 67 |
| A question arrives as a decision, recommendation marked | claude-code/qwen3.5:9b | 0 of 7 | 78244 | 0.0000 | 67 |
| Choosing wakes the agent; the next canvas builds on it | claude-code/qwen3.5:9b | 0 of 3 | 148228 | 0.0000 | 117 |
| A question left open is answered after the run ended | claude-code/qwen3.5:9b | 0 of 3 | 148228 | 0.0000 | 117 |
| "None of these" with a note reaches the agent | claude-code/qwen3.5:9b | 0 of 2 | 21750 | 0.0000 | 30 |
| An answer posted twice wakes once | claude-code/qwen3.5:9b | 0 of 2 | 29764 | 0.0000 | 30 |
| A bad call falls back to text (observed, not forced) | claude-code/qwen3.5:9b | 1 of 7 trials had one |  |  |  |
| A plan arrives as milestones | opencode/qwen3.5:9b | 3 of 5 | 73623 | 0.0000 | 271 |
| A question arrives as a decision, recommendation marked | opencode/qwen3.5:9b | 5 of 5 | 73623 | 0.0000 | 271 |
| Choosing wakes the agent; the next canvas builds on it | opencode/qwen3.5:9b | 3 of 3 | 66911 | 0.0000 | 280 |
| A question left open is answered after the run ended | opencode/qwen3.5:9b | 3 of 3 | 66911 | 0.0000 | 280 |
| "None of these" with a note reaches the agent | opencode/qwen3.5:9b | 1 of 1 | 85764 | 0.0000 | 313 |
| An answer posted twice wakes once | opencode/qwen3.5:9b | 1 of 1 | 81618 | 0.0000 | 204 |
| A bad call falls back to text (observed, not forced) | opencode/qwen3.5:9b | 2 of 5 trials had one |  |  |  |
| The page in Chrome: plan, decision, choice, next canvas, return | claude-code/deepseek-flash | 1 of 1 | 126736 | 0.0219 | 47 |
| The page with the text form alone | claude-code/deepseek-flash | 1 of 1 | 93632 | 0.0176 | 29 |
| The page in Chrome: plan, decision, choice, next canvas, return | opencode/qwen3.5:9b | 0 of 1 | 70661 | 0.0000 | 281 |
| The page with the text form alone | opencode/qwen3.5:9b | 0 of 1 | 0 | 0.0000 | 240 |


"Passed" counts the trials that carry the item. One trial carries several items, so a row's tokens, cost and seconds are the mean of those trials (all runs of the thread, the woken ones included), and two rows can share a trial. Tokens count input, output and cache reads. "Builds on the choice" is a rough test: at least half of the chosen option's longer words come back in the next canvas; the raw records hold the words to judge by eye. The fall-back row is observed and not forced: no trial made a model call badly on purpose.

In all, the throwaway server's ledger shows about $0.43 spent on DeepSeek for 66 runs, set-aside trials, stopped runs and the server's daily memory reviews included.

## What it shows

- **Claude Code on DeepSeek did every item** it was asked to: the plan as milestones, the question as a decision with the recommendation marked and preselected, a choice that woke the agent whose next canvas used it, a question answered after its run had ended (the next day, with no waiting), "None of these" with a note quoted in the wake's task, an answer posted twice waking once (and a different second answer refused with 409), and the `outside` mark on both the server's record and the page.
- **The plan does not always come first.** In several trials the agent asked its question in the first canvas and showed the milestones in the next, built on the choice. The item "a plan arrives as milestones" is therefore counted over the whole thread.
- **The page worked in a real browser,** with the choice settled in place, the next canvas under it, the plan back after a reload, and only its own origin in its network log. With the drawing library blocked it showed each canvas's text and a plain form, and the choice went through.
- **The small model did less well, and differently by harness.** On `claude-code` it wrote blocks as plain text in 5 of 7 trials, calling no tool at all; one trial called `show` badly, was asked to repair it and a fall-back canvas was kept (the only fall-back seen on that harness); one used the shell and stalled on a held command. On `opencode` it called `show` and the whole choice chain worked in every trial that reached a question; it fell back to text in 2 of 5 trials.
- **The fall-back is real but was not forced.** It happened in 3 of 22 trials by itself, which shows that a canvas is never empty, and nothing here measures how often a model would repair on the second try.

## What failed, and why

- **The first outside trial and the first page run were my setup:** the project had no webhook secret, and the page run's browser hung asking for cookies (HttpOnly). Both are in `results/set-aside/`, with the trial that the daily limit of 20 runs blocked, and the outside trial that ran on the planner without the page reader.
- **Two runs stalled on the shell.** A planner without `pages.read` and one small-model run called the shell, and the guarded shell held each command for a person's approval, so the run waited. The planner was made by `planner/scripts/setup.js`, which leaves `builtins` unset, so on Claude Code it had the default level, `guarded`: a shell whose every command is decided first, and this server had no command judge, so each command waited for a person. That is the guarded shell doing what RFC 0066 says. An agent set to `builtins: none` has no shell on Claude Code: agent-workspace starts it with `--tools Skill` and the session's own tools only, as its `builtins_test.go` checks.
- **`fella agents add` cannot set `canvas`,** so the example makes its agent with the SDK.
- **Not tried:** Qwen on Claude Code for the outside item, a second small model, and a model that fails the check on purpose.

## Notes for the server and the kit

- **The answer does not say which run it woke.** The page finds the woken run by listing the visitor's runs with the thread label, which the example's `next` route does. A `run_id` in the answer's reply (when it is known) would save that.
- **Nothing found in agent-canvas.** The renderer drew every canvas, the settled choice and the note correctly in Chrome.

## Rounds set aside

| File | What | Why set aside |
|---|---|---|
| `results/set-aside/smoke-first.jsonl` | One DeepSeek choice trial | The "builds on the choice" test then needed the option's whole title; the run itself did what was asked, and the test was loosened afterwards |
| `results/set-aside/set-aside-outside-setup.jsonl` | One outside trial | No webhook secret, and the agent used the shell |
| `results/set-aside/blocked-by-runs-per-day.jsonl` | Seven trials | The agent's 20 runs a day were used up; they ran nothing |
| `results/set-aside/outside-on-the-wrong-app.jsonl` | One outside trial | Run on the planner that has no page reader, so it used the shell and was stopped |
| `results/set-aside/page-first-attempt.jsonl`, `page-second-attempt.jsonl` | Page runs | The script hung reading the browser's cookies; its checks for milestones, "builds on the choice" and the text form were also wrong and were corrected |
