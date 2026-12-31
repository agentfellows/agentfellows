# Choose where to run it

AgentFellows runs wherever you choose: on your own computer, on a server you rent or own, or on a Kubernetes cluster. Every way runs the same system, with the same API and console, so you can start on your computer and move later.

| Where | Suits | How |
|---|---|---|
| Your computer | Trying it, building your application, one person's agents | `fella`, as below and in the [Quickstart](quickstart.md) |
| A server | A team, with agents that run all day | Docker Compose, as [Run it on a server](server.md) shows |
| Kubernetes | A cluster you already run | Helm, as [Run it on Kubernetes](kubernetes.md) shows |

Wherever the server runs, coding agents' sandboxes can run on other machines too, as [Add sandbox hosts](sandbox-hosts.md) explains.

## Run it on your computer

`fella init DIR` creates a system in one folder:

| File | What it is |
|---|---|
| `fella.toml` | The processes, the order they start in, and how each shows it is ready |
| `env` | The system's keys, with a file for each process. Only you can read them |
| `app.env` | What an application needs: the server's address, and where its key is |
| `key` | The application's API key, written on the first start |
| `compose.yaml` | The database. Its data is in a Docker volume. In a system [without Docker](quickstart.md#without-docker), there is a folder `database` instead |
| `aw/` | What agent-workspace keeps, and the models' prices |
| `broker/` | The keys to outside services |

The folder holds keys, so please keep it out of version control.

`fella init` picks free ports, so several systems can run on one machine. If you want to change a port, change it in every file in the folder that names it.

### Start, stop and check it

```sh
fella up -c DIR/fella.toml                # start now and at every login (macOS)
fella up --foreground -c DIR/fella.toml   # start in this terminal
fella status -c DIR/fella.toml
fella logs server -c DIR/fella.toml
fella down -c DIR/fella.toml
```

`fella` restarts a process that fails, and `fella down` keeps all of your data.

### Use another model

`fella init DIR --model NAME` chooses the model a new system uses, and [Another model](quickstart.md#another-model) shows how to change it later. If you add a model later, put its price in `aw/prices.toml` (0 for a local model) and restart.

### Remove a system

When you no longer need a system, these commands delete it together with its data:

```sh
fella down -c DIR/fella.toml
fella key --forget -c DIR/fella.toml
docker compose -f DIR/compose.yaml down --volumes
rm -r DIR
```

## Next steps

- Build your first application with the [tutorial](tutorial.md).
- Move to a server for your team with [Run it on a server](server.md).
