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

Each command takes `-c FILE`, the system's `fella.toml`. Without it, `fella` uses `FELLA_CONFIG`, or `fella.toml` in the current folder.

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
