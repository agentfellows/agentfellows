# RFC 0002: Updates

- **Status:** Accepted; built on 2026-10-22
- **Date:** 2026-10-22

## Summary

`fella update app/versions/<version>` moves a running system to a new version and, if the new version does not come up healthy, back to the one before. fella knows how to stop, switch and start a system; the application knows how to stop taking on work and how to keep a copy of its data. The parts file names the application's commands, and fella runs them at the right moment.

## Versions side by side

Each version is a whole folder: the programs, anything they read from disk, and the version's own parts file. The folders live in a `versions` folder, and a link beside it, `current`, names the one that runs:

```
app/
  versions/
    1.4.0/   fella.toml, bin/, …
    1.5.0/   fella.toml, bin/, …
  current -> versions/1.5.0
```

The system is started from `app/current/fella.toml`, so the login item never changes. The link is replaced in one step (a new link renamed over the old), so there is never a moment without one. Paths inside a parts file are the version's own, so a version can change its parts, its programs and its environment.

## The steps

```toml
[update]
keep = 3            # old versions kept beside the current one
wait = 600          # seconds the new version may take to be up
prepare = ["bin/desk", "version"]
drain = ["bin/desk", "drain", "--wait", "10m"]
backup = ["bin/desk", "backup"]
check = ["bin/desk", "health"]
resume = ["bin/desk", "drain", "--end"]
```

1. **Prepare,** from the new version: it proves it runs on this machine. On failure nothing has changed.
2. **Drain,** from the running version: it stops taking on work and lets work in progress end.
3. **Back up,** from the running version: it keeps a checked copy of its data. If drain or backup fails, the update is abandoned: the running version is told to resume, and nothing has changed.
4. **Switch:** the system is stopped, the link moved, and the system started again from the new version, the way it ran before (the login item on macOS, otherwise in the background). Parts run once, such as migrations, run as part of starting.
5. **Check:** every part others need is up within `wait`, then the new version's check passes.
6. **Resume:** the version that runs at the end takes on work again.
7. **Back:** if the new version is not up, or its check fails, the system is stopped, the link moved back, and the old version started and checked again; it is told to resume, with the outcome `rolled_back`.
8. **Tidy:** after an update, old versions past the newest `keep` are removed (by when their parts file was written); the current one never is.

A step left out is skipped. Each command runs from the parts file's folder with the parts' shared environment, and is told `FELLA_UPDATE_FROM` and `FELLA_UPDATE_TO`, and when resuming `FELLA_UPDATE_OUTCOME` (`updated`, `rolled_back` or `abandoned`) and `FELLA_UPDATE_ERROR`, so the application can record the update in its own way. fella keeps its own history in `updates.jsonl` beside the status file.

A system that is not running is not updated: it could not drain or back up. The first version, with no `current` yet, is simply linked and started.

## What fella does not do

- **Restore data.** fella never touches the application's data. Data a new version changed is the application's to keep readable by the version before (its migrations only add), or to restore from the backup step's copy, by a person, into a fresh place.
- **Fetch or verify versions.** A version arrives as a folder; how it was downloaded and whose signature it carries is the installer's business.

## Left for later

- `fella rollback`: an update to the version before, by name. Today `fella update app/versions/<old>` does it, draining and backing up first.
- The version that runs, in `fella status`.
