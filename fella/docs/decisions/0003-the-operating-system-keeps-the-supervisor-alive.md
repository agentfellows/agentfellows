# ADR 0003: The operating system keeps the supervisor alive: a launchd agent on macOS

- **Status:** Accepted
- **Date:** 2026-10-21

## Context

The supervisor keeps the parts running, but something must keep the supervisor running: start it at login, and again if it crashes, without a terminal open. A program started from a terminal in the background can be suspended by the shell when it reads the terminal, and holds its ports while doing nothing.

## Decision

On macOS, `fella up` writes a launchd agent for the person's own session (`~/Library/LaunchAgents/dev.agentfellows.fella.<name>.plist`) and loads it. launchd runs `fella supervise`, with `RunAtLoad` so it starts at every login and `KeepAlive` on an unsuccessful exit so a crashed supervisor comes back. The supervisor ends successfully when stopped, so launchd leaves it stopped. `fella down` unloads the agent and removes the file, so a stopped system stays stopped after the next login.

The agent carries the `PATH` of the shell that ran `fella up`, since launchd starts agents with a bare environment.

On other systems, `fella up --foreground` runs the supervisor for a service manager the person already uses.

## Consequences

- No terminal is needed after `fella up`, and the system is back after a restart.
- A change to `PATH` takes effect at the next `fella up`.
- A systemd unit written by fella, for Linux, is left for later.
