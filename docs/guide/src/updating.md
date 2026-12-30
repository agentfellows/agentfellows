# Back up and update

A system keeps its data in two places: the database, and the system's folder with its settings and keys. This page shows how to back up both, restore them, and update to a new release.

## Back up a system

A system's data lives in its database, and its settings and keys live in its folder. Back up both. In this example the folder is `my-desk`, and you run each command in the folder that holds it:

```sh
docker compose -f my-desk/compose.yaml exec -T postgres \
  pg_dump -U postgres -Fc fella > fella.dump
tar -czf my-desk.tar.gz --exclude='*.sock' my-desk
```

The second file holds keys, so keep it somewhere private. If your project keeps [files](files.md) in another folder, back that folder up too.

If your system runs [without Docker](quickstart.md#without-docker), its database is in the folder too. Stop the system with `fella down`, make the second file, and start it again. To restore, unpack that file and run `fella up`.

## Restore from a backup

To restore, unpack the folder to the same place, start only the database, and load the data:

```sh
tar -xzf my-desk.tar.gz
docker compose -f my-desk/compose.yaml up -d
docker compose -f my-desk/compose.yaml exec -T postgres \
  sh -c 'until pg_isready -h 127.0.0.1; do sleep 1; done'
docker compose -f my-desk/compose.yaml exec -T postgres \
  pg_restore -U postgres -d fella --no-acl < fella.dump
docker compose -f my-desk/compose.yaml stop
```

Then start the system with `fella up`.

## Update to a new release

Back up first. Then install the new release the way you installed the first one, and restart the system:

```sh
curl -fsSL https://raw.githubusercontent.com/agentfellows/agentfellows/main/install.sh \
  | sh    # or: brew upgrade fella
fella restart -c my-desk/fella.toml
```

If you built from source, run these in the folder that holds both repositories:

```sh
git -C agent-workspace pull
git -C agentfellows pull
(cd agent-workspace && make build)
(cd agentfellows && cargo build -p fella -p agentfellows-server)
agentfellows/target/debug/fella restart -c my-desk/fella.toml
```

The database is updated as the system starts. If you built from source and use agents in sandboxes, run `make image` in `agent-workspace` as well.

On Linux, or if you started the system with `--foreground`, stop it with Ctrl-C and start it again in place of the last command.

## Next steps

- Check the system after an update with [health and metrics](health.md).
- Read what changed in each release in the [changelog](https://github.com/agentfellows/agentfellows/blob/main/CHANGELOG.md).
