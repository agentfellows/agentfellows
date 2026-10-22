# RFC 0001: The first version

- **Status:** Accepted; built on 2026-10-21
- **Date:** 2026-10-21

## Summary

One command brings a self-hosted agent system up and keeps it up: `fella up`. The first version reads a parts file, supervises the parts, records their state and logs, and on macOS starts the system at every login.

## The parts file

`fella.toml` names the system and lists its parts as `[[part]]` tables: `name`, `run` (a list), `dir`, `env`, `after`, `ready` (`tcp://host:port`, `unix:///path`, `http://host:port/path`), `ready_timeout`, `once`, `optional`, `stop_timeout`. The file may name `env_files` of `NAME=value` lines and an `env` table every part gets. It is checked whole before anything starts: unknown fields, unknown or circular `after`s, an empty `run`, a `ready` on a part run once, and names that are not lower case letters, digits and dashes are refused with what to fix.

## The supervisor

- A part starts once every part it names in `after` is ready, running or done; an optional part that has failed does not hold back the parts after it.
- A part with a readiness check is ready when the check answers; one not ready within `ready_timeout` is stopped and counts as a failure. A part run once is done when it ends with 0. A part with no check is running once started.
- A part that ends badly is started again after a pause of 1, 2, 4, … seconds up to a minute. After 5 failures in 10 minutes it is left failed. A part that ends well by itself is left exited.
- On TERM or Ctrl-C, parts are stopped in reverse order of starting: TERM to the part's process group, KILL after `stop_timeout`.
- Each part's output goes to its own log file; the supervisor's own lines go to its standard error, which launchd writes to `fella.log`.
- The status file is written whole after every change.

## Commands

`up`, `down`, `restart`, `status`, `logs`, `check`, and `supervise` (what `up` asks launchd to run). See the README.

## Left for later

- A systemd unit on Linux.
- Restarting the parts that depend on a part that restarted.
- Health checks after a part is ready, and notices when a part fails.
- Installing programs: fella runs what is already on the machine.

## Exit criteria

- Parts start in order, each after the ones it names are ready, as the tests show.
- A failing part is restarted with pauses and given up on; an optional one does not hold back the parts after it.
- `fella down` stops every part, and nothing a part started is left running.
- On macOS, after `fella up` and a restart of the machine, the system runs with no terminal open.
