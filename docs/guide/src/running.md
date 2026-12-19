# Self-hosting

A system runs on your computer with `fella`, [on a server](server.md) with Docker Compose, or [on Kubernetes](kubernetes.md) with Helm.

## On your computer

`fella init DIR` makes a system in one folder:

| File | What it is |
|---|---|
| `fella.toml` | The processes, the order they start in, and how each shows it is ready |
| `env` | The system's keys, a file for each process. Only you can read them |
| `app.env` | What an application needs: the server's address, and where its key is |
| `key` | The application's API key, written on the first start |
| `compose.yaml` | The database. Its data is in a Docker volume |
| `aw/` | What agent-workspace keeps, and the models' prices |
| `broker/` | The keys to outside services |

The folder holds keys. Keep it out of version control.

`fella init` chooses ports that are free, so several systems can run on one machine. To change a port, change it in every file in the folder that names it.

### Commands

```sh
fella up -c DIR/fella.toml                # start now and at every login (macOS)
fella up --foreground -c DIR/fella.toml   # start in this terminal
fella status -c DIR/fella.toml
fella logs server -c DIR/fella.toml
fella down -c DIR/fella.toml
```

`fella` restarts a process that fails. `fella down` keeps all data.

### Another model

`fella init DIR --model NAME` chooses the model that `app.env` names. For one you add later, add its price to `aw/prices.toml` (0 for a local model) and restart.

### Removing a system

These commands delete the system and its data:

```sh
fella down -c DIR/fella.toml
docker compose -f DIR/compose.yaml down --volumes
rm -r DIR
```
