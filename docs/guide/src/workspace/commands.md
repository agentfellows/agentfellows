# Commands

| Command | What it does |
|---|---|
| `aw run -f FILE` | Start a session and open the agent in your terminal |
| `aw run -f FILE --prompt "..."` | Run a session headless: the prompt in, the output out. Also `--prompt-file`, or stdin |
| `aw watch ID` | A session's time, spend and events as they happen |
| `aw sessions` | Every session, with its outcome and cost |
| `aw events ID` | A session's record, as JSON lines |
| `aw workspaces` | Workspaces kept between sessions |
| `aw manifest validate FILE` | Check a session file |
| `aw prices [MODEL]` | The price table in effect, or one model's price |
| `aw serve` | The HTTP API, for applications |
| `aw version` | The version |

## Options of `aw run`

| Option | What it sets |
|---|---|
| `--sandbox` | `docker` (the default), `apple` or `none` |
| `--harness` | One of the session's harnesses, instead of the first |
| `--upstream` | The model service's address. Default `https://api.anthropic.com` |
| `--output-format` | `text`, `json` or `stream-json`, headless |
| `--keep` | Keep the sandbox after the session |

## Environment

| Variable | What it sets |
|---|---|
| `AW_HOME` | Where `aw` keeps its files. Default `~/.agent-workspace` |
| `AW_UPSTREAM_API_KEY` | Your model key. Falls back to `ANTHROPIC_API_KEY` |
| `AW_PRICES` | Your price file. Default `$AW_HOME/prices.toml` |
| `AW_API_KEY` | The key `aw serve` requires |
