# ADR 0004: Updates switch a link between whole versions; the application's steps are commands

- **Status:** Accepted
- **Date:** 2026-10-22

## Context

A system run by fella must be updated while it holds work and data. Replacing programs in place leaves no way back, and the steps that keep an update safe, such as letting work end and keeping a copy of the data, mean something different in every application.

## Decision

Each version is a whole folder under `versions`, with its own parts file, and a link `current` names the one that runs (RFC 0002). `fella update` stops the system, moves the link and starts it again, and moves the link back if the new version is not up and healthy in time. The application's own steps (prepare, drain, backup, check, resume) are commands named in the parts file's `[update]` table; fella runs them at fixed moments and tells them what the update is through the environment. fella never touches the application's data.

## Consequences

- Going back is moving a link: the old version is still there, whole.
- fella stays general: any application gets safe updates by naming its commands.
- An application whose data a new version changes must keep it readable by the version before, or the way back needs its backup.
