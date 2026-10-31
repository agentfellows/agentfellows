# RFC 0003: A command before start

**Status:** Accepted, 2026-10-31. Built.

## Summary

A parts file may name a command that runs each time the supervisor starts, before any part: `[start] before`. It may rewrite the parts file, which is read again after it. A system uses it to settle what changes while it is stopped, such as a port another program took, so its parts start rather than fail.

## Why

A system chooses its ports once, when it is installed, and writes them into its parts file. If another program takes one while the system is stopped, the part that needs it fails at the next start, at login perhaps, with no one there. Only something that runs before the parts, every time, can choose again. The supervisor is the only program certain to run then.

## What it does

```toml
[start]
before = ["bin/research-desk", "settle-ports"]
```

- **When:** each time `fella supervise` starts, which is at login, at `fella up`, and when an update starts a new version, before any part.
- **How:** a program and its arguments, no shell, run from the parts file's folder, a relative program being the version's own, as `[update]`'s steps are. It gets the parts' shared variables and `FELLA_CONFIG`, the parts file's path.
- **After:** the parts file is read again, so the parts start as the command left it.
- **On failure:** the command's failure, or a file that no longer reads, is written to fella's log, and the parts start from the file as first read. A check that fails never keeps the system down.

## Not

fella does not choose ports or know what the command does: what to settle is the system's own.
