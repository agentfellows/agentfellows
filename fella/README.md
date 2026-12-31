# fella

Run an agent system's processes on one machine. An agent system is rarely one program: it's a database, a secrets broker, a sandbox service, a model gateway and the application itself. fella starts them in the right order, waits until each one answers before starting what needs it, keeps them running, starts the whole system at login on macOS, and stops it cleanly.

fella is the command-line tool of AgentFellows, the open-source backend for agent apps ([agentfellows.dev](https://agentfellows.dev)).

## What it does

- **A new system,** `fella init DIR`: an AgentFellows server and everything it needs, in a folder of its own ([RFC 0004](docs/rfcs/0004-a-new-system.md)).
- **A system file,** `fella.toml`: each process's program, its folder and environment, the processes it starts after, and how to tell it's ready (a TCP port, a Unix socket, or an HTTP check answering 2xx). A process can run once, such as a migration, and a process can be optional.
- **A supervisor** that starts each process when the processes before it are ready, restarts a process that fails (with pauses that double up to a minute), gives up on a process after 5 failures in 10 minutes, and stops everything in reverse order: TERM to each process's process group, then KILL after its stop timeout.
- **Logs and status:** one log file for each process, and a status file (JSON) that any other program can read.
- **Updates,** `fella update app/versions/<version>`: whole versions side by side with a link to the one that runs; the application's own drain, backup, check and resume commands run at the right moments; and the version before starts again if the new one doesn't come up healthy (RFC 0002).
- **Drafting and trying a connector,** `fella connectors draft` and `fella connectors stand-in`: a connector file drafted from a service's API description, and a local server that answers like the service, using armory's library ([control-plane RFC 0059](../control-plane/docs/rfcs/0059-growing-the-catalogue.md)).
- **Agents,** `fella agents add FILE`: makes an agent from an agent file, its settings between `---` lines at the top and its instructions below.
- **Skills and plugins,** `fella skills` and `fella plugins`: manage the system's skill library and its plugins from Tuff packs, through the server's API, the same way an application would ([ADR 0005](docs/decisions/0005-fella-is-the-command-line.md)).
- **Starting at login on macOS,** as a launchd agent in your own session, which carries the `PATH` and language settings of the shell that ran `fella up` (launchd starts agents with almost none). `fella down` removes it, so a stopped system stays stopped.

On Linux, you can run the supervisor (`fella up --foreground`) under your own service manager. A systemd unit written by fella isn't available yet.

## A system file

```toml
name = "research-desk"
env_files = ["~/.config/research-desk/env"]

[[process]]
name = "postgres"
run = ["postgres", "-D", "~/research-desk/postgres"]
ready = "tcp://127.0.0.1:5432"

[[process]]
name = "migrate"
run = ["research-desk", "migrate"]
after = ["postgres"]
once = true

[[process]]
name = "broker"
run = ["research-desk-broker", "serve"]
after = ["postgres"]
ready = "unix://~/.research-desk/broker.sock"

[[process]]
name = "app"
run = ["research-desk", "serve"]
after = ["migrate", "broker"]
ready = "http://127.0.0.1:8080/health"

[[process]]
name = "local-models"
run = ["ollama", "serve"]
optional = true
```

`run` is a list, and no shell reads it. A leading `~` means your home folder. Relative paths are read from the file's own folder, which is also each process's working folder unless `dir` says otherwise. Each process gets fella's environment, then the `env_files` (`NAME=value` lines), then the file's `env`, then its own `env_files` and `env`. Putting a key in the `env_files` of just the processes that need it keeps it away from the others. `secrets = { NAME = "SERVICE" }` gives a process a variable from the Mac's Keychain or the desktop's keyring instead, where the value is under that service with the variable's name as its account.

Per process: `ready_timeout` (seconds, default 60: a process that isn't ready by then is stopped and counts as a failure) and `stop_timeout` (seconds, default 10, before KILL).

## Commands

```
fella init [DIR]     make a new AgentFellows system in DIR, or in the folder you choose (RFC 0004); --model MODEL, --aw PATH, --local
fella up             start now and at every login (macOS); --foreground to run in this terminal
fella down           stop; stays stopped until fella up
fella restart
fella status         each process's state; --json for the status file
fella logs PROCESS   follow a process's log; fella's own without a process; -n LINES, --no-follow
fella key            add or change your model provider's API key; --forget removes it from the Keychain or keyring
fella check          read the system file and show the starting order
fella update DIR     move the running system to the version in DIR, and back if it fails
fella invite NAME    invite a person to the console: prints the link they join with
```

Each takes `-c FILE` (default `./fella.toml`, or `FELLA_CONFIG`). Status lives in `~/Library/Application Support/fella/<name>/status.json` and logs in `~/Library/Logs/fella/<name>/` on macOS; under `$XDG_STATE_HOME/fella/<name>/` elsewhere; `FELLA_HOME` moves both.

## Agents, skills and plugins

```
fella agents add FILE [--profile NAME] [--update]   an agent from its file

fella skills list
fella skills show NAME [--version N]
fella skills add FOLDER [--name NAME] [--expect-version N]
fella skills remove NAME [--yes]
fella skills move NAME [--yes]          from Skills/NAME/ in the project's files to the library

fella plugins add SOURCE [--path DIR | --paths a,b] [--trusted]
fella plugins add --archive URL --archive-fingerprint sha256:... [--trusted]
fella plugins list
fella plugins show NAME
fella plugins update NAME
fella plugins scan NAME
fella plugins trust NAME
fella plugins remove NAME
```

These commands talk to the system's server, which they find in the `app.env` that `fella init` wrote beside `fella.toml`. For a server on another machine, set `FELLA_URL` and `FELLA_KEY` in the environment instead. Every command takes `--json` and prints the server's answer.

- **A skill** is a folder holding a `SKILL.md`. `fella skills add` saves it as a new version of the skill with the folder's name, leaving out hidden files. A save over a version that someone else has made in the meantime is turned away.
- **A plugin's source** is `github.com/OWNER/REPO@TAG`, or any Git URL with `@TAG` or `@BRANCH`. `--path` names the pack's folder when it isn't at the top of the repository.
- **A change is shown first.** `add`, `update`, `trust` and `remove` print the plan before doing anything: each skill new, changed or removed, each MCP server that will wait for a person, what a scan of the files found, whether the plugin will be trusted, and when the plan expires. Then they ask `Apply? [y/N]`.
- **A script applies only a plan someone has read.** `--yes` works together with `--fingerprint`, the fingerprint printed with the plan. With `--json` and no `--yes`, a command prints the plan and applies nothing:

```sh
fp=$(fella plugins add github.com/acme/review-kit@v1.0.0 --json | jq -r .fingerprint)
fella plugins add github.com/acme/review-kit@v1.0.0 --yes --fingerprint "$fp"
```

A plugin's MCP servers wait for a person to add them on the console's Tools page, along with their secrets and sign-in.

## Drafting a connector

`fella connectors draft` writes a connector and its provider from a service's OpenAPI 3 description, a JSON file, an https address or the service's domain looked up in the APIs.guru directory, for a person to finish ([control-plane RFC 0059](../control-plane/docs/rfcs/0059-growing-the-catalogue.md)). It reads and writes files only, using armory's drafting code, so it needs no server.

```
fella connectors draft DESCRIPTION [--api NAME] [--name NAME] [--category CATEGORY]
                       [--only ID_OR_TAG,...] [--base https://...] [--out DIR]
```

A domain, such as `stripe.com`, is looked up in the APIs.guru directory, or the one `FELLA_APIS_GURU_URL` names ([control-plane RFC 0070](../control-plane/docs/rfcs/0070-bring-any-connector.md)); a domain with several APIs lists them, and `--api` names one, such as `googleapis.com --api tasks`. `stand-in` and `add` take a domain too.

It writes `DIR/providers/NAME.toml` and `DIR/connectors/NAME.toml`, leaving any file that already exists untouched, and lists what to check before the connector is used. What it fills in and what it guesses is described in [armory's README](../armory/README.md#drafting-a-connector).

```
fella connectors stand-in DESCRIPTION [--port N]
```

This starts a local server on 127.0.0.1 (port 8790 unless you give another) that answers like the service from the same description, accepts any key and checks the request's shape, until you press Ctrl-C. A connection reaches it when its base setting, `api` in a drafted connector, is `http://127.0.0.1:PORT` ([armory's README](../armory/README.md#trying-a-connector-with-no-account)).

## A project's own connectors

A project keeps connectors of its own beside the catalogue, through the server ([control-plane RFC 0070](../control-plane/docs/rfcs/0070-bring-any-connector.md)):

```
fella connectors add DESCRIPTION [--api NAME] [--name NAME] [--only ...] [--base ...]
fella connectors add --connector FILE --provider FILE
fella connectors update NAME --connector FILE --provider FILE
fella connectors list
fella connectors show NAME [--version N]
```

`add DESCRIPTION` drafts here and saves the draft as version 1; `add` and `update` with files save files a person edited, such as a draft with its levels changed. Each save is a version the server checks as any connector. `show` prints what an admin reads before approving: the hosts, each action's level, whether it asks first or reads outside text, and what the draft said to check. No agent uses a version until an admin approves it with a passkey; a key can't approve one.

## Updates

To update, keep each version in its own folder, `app/versions/<version>/`, with its own `fella.toml`, and start the system from `app/current/fella.toml`, where `current` is a link to the version that runs. Then name your application's steps:

```toml
[update]
keep = 3
drain = ["bin/research-desk", "drain"]
backup = ["bin/research-desk", "backup"]
check = ["bin/research-desk", "health"]
resume = ["bin/research-desk", "drain", "--end"]
```

`fella update app/versions/1.5.0` asks the running version to drain and back up, switches the link, starts the new version and runs its check. If the new version isn't up in time or its check fails, the link goes back and the old version starts again. Each step is told `FELLA_UPDATE_FROM`, `FELLA_UPDATE_TO` and, when resuming, `FELLA_UPDATE_OUTCOME`. fella leaves your data alone. A new version's migrations should only add, so that the version before still runs on them. See [RFC 0002](docs/rfcs/0002-updates.md).

## Before start

A command can run each time the supervisor starts, before any process, to settle what changed while the system was stopped, such as a port another program took:

```toml
[start]
before = ["bin/research-desk", "settle-ports"]
```

It receives the processes' shared variables and `FELLA_CONFIG`, and may rewrite the system file, which fella reads again before starting the processes. If it fails, fella says so in its log and starts the processes anyway. See [RFC 0003](docs/rfcs/0003-a-command-before-start.md).

## Build and test

```
cargo build
cargo test
```

The tests run real processes (`sh`, `sleep`, `python3`) under the supervisor.

## License

Apache 2.0.
