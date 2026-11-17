# RFC 0031: A project's notes

**Status:** Proposed and built, 2026-11-17. Builds on [RFC 0014](0014-conversations.md) step 3 (an agent's core notes).

## Summary

An agent's core notes are a short block given to every run of that agent. What the people of a project want every agent to know, who they are, what the project is, how they like work done, has to be written into each agent's notes again, and an agent added later starts without it.

This RFC adds one block for the whole project:

- `GET /v1/project/notes` answers `{"text": "...", "updated_at": ..., "updated_by": ...}`, empty text when there are none.
- `PUT /v1/project/notes` with `{"text": "..."}` replaces them, empty to clear them.

## In every run

Every run of every agent in the project is given the project's notes, under the heading "About the people you work for", before the agent's own core notes. A summary run, which only folds a conversation, is given neither.

## Who writes them

A person, with their session: every agent is told the project's notes, so an API key cannot write them, and no agent has a tool for them. At most 2,000 characters, as core notes. Each change is in the audit chain as `project_notes.set`, with the sizes before and after and never the text.

## Not in this RFC

- **An agent proposing a change.** An application can let an agent suggest words and have a person save them.
- **Notes per group.** A department's or a team's notes may follow if projects ask for them.
