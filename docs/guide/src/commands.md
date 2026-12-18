# Commands

## fella

| Command | What it does |
|---|---|
| `fella init DIR` | Makes a new system in `DIR`. `--model NAME` sets its model, and `--aw PATH` says where `aw` is |
| `fella up` | Starts the system now and at every login (macOS). `--foreground` starts it in this terminal |
| `fella down` | Stops the system until the next `fella up` |
| `fella restart` | Stops it and starts it again (macOS) |
| `fella status` | Shows each part's state. `--json` gives it as JSON |
| `fella logs PART` | Follows a part's log. `-n LINES` sets how many lines to show first, and `--no-follow` stops after them |
| `fella check` | Reads the parts file and shows the starting order |
| `fella update DIR` | Moves the system to the version in `DIR`, and back if it fails to start |
| `fella skills list` | Lists the skill library: each skill's version, files, source and the agents that name it |
| `fella skills show NAME` | Shows a skill's files and versions. `--version N` shows an earlier one |
| `fella skills add FOLDER` | Saves the folder as a skill, a new version when it exists. `--name NAME` names it, and `--expect-version N` refuses a save over a newer version |
| `fella skills remove NAME` | Removes a skill no agent names |
| `fella skills move NAME` | Saves `Skills/NAME/` from the project's files to the library |
| `fella plugins add SOURCE` | Plans installing a plugin from `github.com/OWNER/REPO@TAG` or any Git URL with `@REF`, then asks before applying. `--path DIR` names the pack's folder, `--paths a,b` picks folders of skills, `--archive URL --archive-fingerprint sha256:...` installs an archive, and `--trusted` trusts an archive |
| `fella plugins list` | Lists the plugins: version, source, trust and waiting MCP servers |
| `fella plugins show NAME` | Shows a plugin, its skills and its MCP servers |
| `fella plugins update NAME` | Plans an update from the source recorded |
| `fella plugins scan NAME` | Scans the plugin's files |
| `fella plugins trust NAME` | Plans trusting it: an archive at its fingerprint, a repository at the commit installed |
| `fella plugins remove NAME` | Plans removing it |
| `fella connectors draft DESCRIPTION` | Writes a connector and its provider from an OpenAPI 3 description, a JSON file, an `https://` address or a service's domain looked up in APIs.guru, and lists what to check. `--api NAME` chooses one of a domain's APIs. `--name`, `--category`, `--only ID_OR_TAG,...`, `--base URL` and `--out DIR`. Needs no server |
| `fella connectors draft --piece PACKAGE[@VERSION] --host HOST,...` | Writes a connector that runs an Activepieces piece, from its published metadata, its requests allowed to the hosts named alone. `--name` and `--out DIR`. Needs no server |
| `fella connectors stand-in DESCRIPTION` | Answers like the service on 127.0.0.1 until Ctrl-C. `--port N`, 8790 by default |
| `fella connectors add DESCRIPTION` | Drafts and saves the project's own service as version 1. `--connector FILE --provider FILE` saves files you edited instead |
| `fella connectors update NAME` | Saves `--connector FILE --provider FILE` as the next version |
| `fella connectors list` | Lists the project's own services, each with its newest and approved versions |
| `fella connectors show NAME` | Shows what an admin reads before approving. `--version N` shows an earlier one |

Each command takes `-c FILE`, the system's `fella.toml`. Without it, `fella` uses `FELLA_CONFIG`, or `fella.toml` in the current folder.

`fella skills` and `fella plugins` reach the server named in the system's `app.env`, or `FELLA_URL` and `FELLA_KEY`. Each takes `--json` for the server's answer. A plugin's `add`, `update`, `trust` and `remove` print the plan and ask; `--yes --fingerprint <f>` applies the plan with that fingerprint without asking. See [Skills & plugins](skills.md). `fella connectors add`, `update`, `list` and `show` reach the server the same way; see [Your own services](own-services.md).

## fella-server

| Command | What it does |
|---|---|
| `fella-server migrate` | Creates or updates the database |
| `fella-server init NAME` | Makes a project and its first key. `--key-file PATH` keeps the key in a file |
| `fella-server invite NAME` | Invites a person and prints the link they join the [console](console.md) with |
| `fella-server sign-in-link PERSON --keep\|--remove` | Prints a new sign-in link for someone already in the project, by name or id, who stays the same person: `--keep` their passkeys after the address moved, `--remove` them with their recovery codes and sessions after a lost device |
| `fella-server key renew --key-file PATH` | Replaces the key in a file |
| `fella-server serve` | Answers the API and serves the console |

`fella up` runs these for you.

## fella-broker

| Command | What it does |
|---|---|
| `fella-broker serve` | Keeps the keys and calls outside services |
| `fella-broker run` | Starts a program with a model provider's key from the store |
