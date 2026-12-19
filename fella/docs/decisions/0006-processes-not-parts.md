# ADR 0006: A process, not a part

- **Status:** Accepted
- **Date:** 2026-12-19

## Context

ADR 0002 called each program `fella.toml` runs a part, written `[[part]]`. Readers met the word without knowing what it meant. Other tools that start and watch programs call them processes, as a Procfile and Fly.io do, services, as Docker Compose does, or programs, as supervisord does. In AgentFellows a service is already an outside service, such as GitHub in the catalogue of connections.

## Decision

Each entry is a process, written `[[process]]`. The word changes everywhere fella shows it: the file, its messages, the `PROCESS` column of `fella status`, the `processes` list of the status file, `fella logs PROCESS`, the code and the documents. `fella.toml` is the system file.

A file that still has `[[part]]` is refused with a message that says to rename it. fella reads no `[[part]]`, as nobody outside this repository had written one.

## Consequences

ADR 0002's decision stands with the new word. The records before this one keep the word they were written with.
