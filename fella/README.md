# fella

Run an agent system's parts on one machine. An agent system is rarely one program: a database, a secrets broker, a sandbox service, a model gateway, the application itself. fella starts them in the right order, waits until each one answers before starting what needs it, keeps them running, starts the whole system at login on macOS, and stops it cleanly.

fella is the command-line tool of AgentFellows, open-source agent infrastructure ([agentfellows.dev](https://agentfellows.dev)).

## What works today

- **A parts file,** `fella.toml`: each part's program, its folder and environment, the parts it starts after, and how to tell it is ready (a TCP port, a Unix socket, or an HTTP check answering 2xx). A part can run once, such as a migration, and a part can be optional.
- **A supervisor** that starts each part when the parts before it are ready, restarts a part that fails with pauses that double up to a minute, gives up on a part after 5 failures in 10 minutes, and stops everything in reverse order: TERM to each part's process group, then KILL after its stop timeout.
- **Logs and status:** one log file a part, and a status file (JSON) any other program can read.
- **Starting at login on macOS,** as a launchd agent in your own session, carrying the `PATH` and language settings of the shell that ran `fella up` (launchd starts agents with almost none). `fella down` removes it, so a stopped system stays stopped.

Linux runs the supervisor (`fella up --foreground`) under your own service manager; a systemd unit written by fella is not there yet.

## A parts file

```toml
name = "research-desk"
env_files = ["~/.config/research-desk/env"]

[[part]]
name = "postgres"
run = ["postgres", "-D", "~/research-desk/postgres"]
ready = "tcp://127.0.0.1:5432"

[[part]]
name = "migrate"
run = ["research-desk", "migrate"]
after = ["postgres"]
once = true

[[part]]
name = "broker"
run = ["research-desk-broker", "serve"]
after = ["postgres"]
ready = "unix://~/.research-desk/broker.sock"

[[part]]
name = "app"
run = ["research-desk", "serve"]
after = ["migrate", "broker"]
ready = "http://127.0.0.1:8080/health"

[[part]]
name = "local-models"
run = ["ollama", "serve"]
optional = true
```

`run` is a list, never read by a shell. A leading `~` means your home folder. Relative paths are read from the file's own folder, which is also each part's working folder unless `dir` says otherwise. Each part gets fella's environment, then the `env_files` (`NAME=value` lines), then the file's `env`, then its own `env`.

Per part: `ready_timeout` (seconds, default 60: a part not ready by then is stopped and counts as a failure) and `stop_timeout` (seconds, default 10, before KILL).

## Commands

```
fella up         start now and at every login (macOS); --foreground to run in this terminal
fella down       stop; stays stopped until fella up
fella restart
fella status     each part's state; --json for the status file
fella logs PART  follow a part's log; fella's own without a part; -n LINES, --no-follow
fella check      read the parts file and show the starting order
```

Each takes `-c FILE` (default `./fella.toml`, or `FELLA_CONFIG`). Status lives in `~/Library/Application Support/fella/<name>/status.json` and logs in `~/Library/Logs/fella/<name>/` on macOS; under `$XDG_STATE_HOME/fella/<name>/` elsewhere; `FELLA_HOME` moves both.

## Build and test

```
cargo build
cargo test
```

The tests run real processes (`sh`, `sleep`, `python3`) under the supervisor.

## License

Apache 2.0.
