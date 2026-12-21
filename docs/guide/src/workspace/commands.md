# aw commands

| Command | What it does |
|---|---|
| `aw run -f FILE` | Start a session and open the agent in your terminal |
| `aw run -f FILE --prompt "..."` | Run a session headless: the prompt goes in and the output comes out. You can also use `--prompt-file`, or stdin |
| `aw watch ID` | Show a session's time, spend and events as they happen |
| `aw sessions` | List every session, with its outcome and cost |
| `aw events ID` | Print a session's record, as JSON lines |
| `aw workspaces` | List the workspaces kept between sessions |
| `aw manifest validate FILE` | Check a session file |
| `aw prices [MODEL]` | Show the price table in effect, or one model's price |
| `aw serve` | Start the HTTP API, for applications |
| `aw version` | Show the version |

## Options of `aw run`

| Option | What it sets |
|---|---|
| `--sandbox` | `docker` (the default), `apple` or `none` |
| `--harness` | One of the session's harnesses, instead of the first |
| `--upstream` | The model service's address. The default is `https://api.anthropic.com` |
| `--output-format` | `text`, `json` or `stream-json`, for headless sessions |
| `--keep` | Keeps the sandbox after the session |

## Environment

| Variable | What it sets |
|---|---|
| `AW_HOME` | Where `aw` keeps its files. The default is `~/.agent-workspace` |
| `AW_UPSTREAM_API_KEY` | Your model key. When it isn't set, `aw` uses `ANTHROPIC_API_KEY` |
| `AW_PRICES` | Your price file. The default is `$AW_HOME/prices.toml` |
| `AW_API_KEY` | The key that `aw serve` asks callers for |

## Next steps

- Write a session in [the session file](session-file.md).
- Run sessions over HTTP with [aw serve](serve.md).
