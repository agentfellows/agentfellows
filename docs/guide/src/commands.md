# Commands

AgentFellows has three programs you can run from a terminal. `fella` is the one you use day to day. `fella-server` and `fella-broker` are the server's own programs, which `fella up`, Docker Compose or Kubernetes start for you.

## fella

`fella` is the command line you use day to day: it runs a system on your computer and manages its skills, plugins and services.

### Run a system

| Command | What it does |
|---|---|
| `fella init [DIR]` | Sets up a new system in `DIR`, or in the folder you choose: asks for a model and your API key, starts it and opens the console. `--no-start` only makes it. `--model NAME` sets its model, `--local` runs it without Docker, and `--aw PATH` says where `aw` is |
| `fella up` | Starts the system now and at every login (macOS). `--foreground` starts it in this terminal |
| `fella down` | Stops the system until the next `fella up` |
| `fella restart` | Stops it and starts it again (macOS) |
| `fella status` | Shows each process's state. `--json` gives it as JSON |
| `fella logs PROCESS` | Follows a process's log. `-n LINES` sets how many lines to show first, and `--no-follow` stops after them |
| `fella check` | Reads the system file and shows the starting order |
| `fella update DIR` | Moves the system to the version in `DIR`, and back if it fails to start |
| `fella invite NAME` | Invites a person to the [console](console.md) and prints the link they join with, good once within 24 hours. The system must be running |
| `fella key` | Adds or changes your model provider's API key. `fella restart` puts it to use. `--forget` takes it out of the Keychain or keyring, before you delete a system |

### Manage skills

| Command | What it does |
|---|---|
| `fella skills list` | Lists the skill library: each skill's version, files, source and the agents that name it |
| `fella skills show NAME` | Shows a skill's files and versions. `--version N` shows an earlier one |
| `fella skills add FOLDER` | Saves the folder as a skill, a new version when it exists. `--name NAME` names it, and `--expect-version N` turns away a save over a newer version |
| `fella skills remove NAME` | Removes a skill no agent names |
| `fella skills move NAME` | Saves `Skills/NAME/` from the project's files to the library |

### Manage plugins

| Command | What it does |
|---|---|
| `fella plugins add SOURCE` | Plans installing a plugin from `github.com/OWNER/REPO@TAG` or any Git URL with `@REF`, then asks before applying. `--path DIR` names the pack's folder, `--paths a,b` picks folders of skills, `--archive URL --archive-fingerprint sha256:...` installs an archive, and `--trusted` trusts an archive |
| `fella plugins list` | Lists the plugins: version, source, trust and waiting MCP servers |
| `fella plugins show NAME` | Shows a plugin, its skills and its MCP servers |
| `fella plugins update NAME` | Plans an update from the source recorded |
| `fella plugins scan NAME` | Scans the plugin's files |
| `fella plugins trust NAME` | Plans trusting it: an archive at its fingerprint, a repository at the commit installed |
| `fella plugins remove NAME` | Plans removing it |

### Add your own services

| Command | What it does |
|---|---|
| `fella connectors draft DESCRIPTION` | Writes a connector and its provider from an OpenAPI 3 description, a JSON file, an `https://` address or a service's domain looked up in APIs.guru, and lists what to check. `--api NAME` chooses one of a domain's APIs. Further options are `--name`, `--category`, `--only ID_OR_TAG,...`, `--base URL` and `--out DIR`. It needs no server |
| `fella connectors stand-in DESCRIPTION` | Answers like the service on 127.0.0.1 until Ctrl-C. `--port N`, 8790 by default |
| `fella connectors add DESCRIPTION` | Drafts and saves the project's own service as version 1. `--connector FILE --provider FILE` saves files you edited instead |
| `fella connectors update NAME` | Saves `--connector FILE --provider FILE` as the next version |
| `fella connectors list` | Lists the project's own services, each with its newest and approved versions |
| `fella connectors show NAME` | Shows what an admin reads before approving. `--version N` shows an earlier one |

### Options they share

Each command takes `-c FILE`, the system's `fella.toml`. When you leave it out, `fella` uses `FELLA_CONFIG`, or `fella.toml` in the current folder.

`fella skills` and `fella plugins` reach the server named in the system's `app.env`, or in `FELLA_URL` and `FELLA_KEY`. Each takes `--json` to print the server's answer. A plugin's `add`, `update`, `trust` and `remove` print the plan and ask before applying it. With `--yes --fingerprint <f>`, the plan with that fingerprint is applied without asking. [Give agents skills](skills.md) has the details. `fella connectors add`, `update`, `list` and `show` reach the server the same way, and [Add your own services](own-services.md) covers them.

## fella-server

The server answers the API and serves the console. These commands also help when nobody can sign in.

| Command | What it does |
|---|---|
| `fella-server migrate` | Creates or updates the database |
| `fella-server init NAME` | Makes a project and its first key. `--key-file PATH` keeps the key in a file |
| `fella-server invite NAME` | Invites a person and prints the link they join the [console](console.md) with |
| `fella-server sign-in-link PERSON --keep\|--remove` | Prints a new sign-in link for someone already in the project, given by name or id, who stays the same person. `--keep` keeps their passkeys, for when the address has moved. `--remove` removes them along with their recovery codes and sessions, for when a device is lost |
| `fella-server key renew --key-file PATH` | Replaces the key in a file |
| `fella-server serve` | Answers the API and serves the console |

`fella up` runs these for you.

## fella-broker

The credential broker keeps the keys to outside services, so agents never see them.

| Command | What it does |
|---|---|
| `fella-broker serve` | Keeps the keys and calls outside services |
| `fella-broker run` | Starts a program with a model provider's key from the store |

## Next steps

- Set each program's environment variables in [Configuration](settings.md).
- Start a first system with the [Quickstart](quickstart.md).
