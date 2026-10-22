# ADR 0002: Parts are data, each run in the foreground under one supervisor

- **Status:** Accepted
- **Date:** 2026-10-21

## Context

A self-hosted agent system is several programs that must start in order: a database before the migrations, the migrations before the application, a secrets broker before anything that needs a secret. People run them today from a terminal each, or from a script that starts them in the background and hopes. When one stops, nothing notices; when the machine restarts, nothing comes back.

Tools such as Docker Compose solve this for containers, and the operating system's service managers for single services. An agent system on a laptop often runs neither in containers nor as installed services: it is a few programs from a build, a database from a package manager, and a local model server.

## Decision

We will describe a system's parts in one file, `fella.toml`, as data: each part's program and arguments as a list (never read by a shell), its folder and environment, the parts it starts after, how to tell it is ready, and whether it runs once or is optional. fella knows nothing about any one application.

We will run every part in the foreground, as a child of one supervisor process, each in its own process group. A program that detaches into the background is run with its foreground option instead. So the supervisor always holds each part's process, sees it end, and can stop it and whatever it started.

## Consequences

- Adding a part, or another system, is a change to a file, not to fella.
- fella can restart a part the moment it ends and stop the system completely.
- Programs that only daemonise cannot be parts until they offer a foreground mode.
- One supervisor a system: a second one for the same name is refused.
