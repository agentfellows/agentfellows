# Updating and backups

## Back up

A system's data is in its database, and its settings and keys are in its folder. Back up both. Here the folder is `~/my-desk`:

```sh
docker compose -f ~/my-desk/compose.yaml exec -T postgres \
  pg_dump -U postgres -Fc fella > fella.dump
tar -czf my-desk.tar.gz -C ~ --exclude='*.sock' my-desk
```

The second file holds keys. Keep it somewhere private. If your project keeps [files](files.md) in another folder, back that up too.

## Restore

Unpack the folder to the same place, start only the database and load the data:

```sh
tar -xzf my-desk.tar.gz -C ~
docker compose -f ~/my-desk/compose.yaml up -d
docker compose -f ~/my-desk/compose.yaml exec -T postgres \
  sh -c 'until pg_isready -h 127.0.0.1; do sleep 1; done'
docker compose -f ~/my-desk/compose.yaml exec -T postgres \
  pg_restore -U postgres -d fella --no-acl < fella.dump
docker compose -f ~/my-desk/compose.yaml stop
```

Then start the system with `fella up`.

## Update

Back up first. Then install the new release the way you installed the first one, and restart the system:

```sh
curl -fsSL https://raw.githubusercontent.com/agentfellows/agentfellows/main/install.sh | sh    # or: brew upgrade fella
fella restart -c ~/my-desk/fella.toml
```

If you built it from source, in the folder that holds both repositories:

```sh
git -C agent-workspace pull
git -C agentfellows pull
(cd agent-workspace && make build)
(cd agentfellows && cargo build -p fella -p agentfellows-server)
agentfellows/target/debug/fella restart -c ~/my-desk/fella.toml
```

The database is updated as the system starts. Built from source, if you use agents in sandboxes, run `make image` in `agent-workspace` too.

On Linux, or if you started the system with `--foreground`, stop it with Ctrl-C and start it again in place of the last command.
