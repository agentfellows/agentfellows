# Running a system

`fella init DIR` makes a system that lives in one folder:

| File | What it is |
|---|---|
| `fella.toml` | The parts, the order they start in, and how each shows it is ready |
| `env` | The system's keys, a file for each part. Only you can read them |
| `app.env` | What an application needs: the server's address, and where its key is |
| `key` | The application's API key, written on the first start |
| `compose.yaml` | The database. Its data is in a Docker volume |
| `aw/` | What agent-workspace keeps, and the models' prices |
| `broker/` | The keys to outside services |

Never commit the folder or share it: it holds keys.

The ports are chosen when the system is made, from those free at the time, so several systems can run on one machine. To change one, change it everywhere it is written in the folder.

## Commands

```sh
fella up -c DIR/fella.toml                # start now and at every login (macOS)
fella up --foreground -c DIR/fella.toml   # start in this terminal
fella status -c DIR/fella.toml
fella logs server -c DIR/fella.toml
fella down -c DIR/fella.toml
```

A part that fails is started again. Stopping keeps all data.

## Another model

`fella init DIR --model NAME` chooses the model that `app.env` names. For one you add later, add its price to `aw/prices.toml` (0 for a local model) and restart.

## Removing a system

This deletes its data for good:

```sh
fella down -c DIR/fella.toml
docker compose -f DIR/compose.yaml down --volumes
rm -r DIR
```
