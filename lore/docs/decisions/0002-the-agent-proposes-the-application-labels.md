# ADR 0002: The agent proposes; the application labels and decides

- **Status:** Accepted
- **Date:** 2026-10-20

## Context

An agent's memory is read back into its later runs, and, once shared, into other agents' runs. Whatever writes to it can steer those runs. An agent that read a web page, an email or a document may have been given instructions by whoever wrote it; if that agent could choose where a record goes, or say it is trustworthy, one poisoned page would reach every run that reads that memory.

Memory systems that let a model decide what to keep, and rewrite memory as they go, also make it hard to say afterwards what an agent was shown and why.

## Decision

We will split the work between the two sides:

- **The agent** proposes text and a kind (fact, lesson, preference, episode), and asks to recall or forget.
- **The application,** the trusted side, decides the scope a record is written to, the scopes a run may read, and the trust label. A record is `untrusted` unless the application says otherwise, and the application should mark a record untrusted whenever the run that wrote it had read outside content.

Every call names its scopes; there is no call that reads every scope. A record in another scope is reported as not found, so a caller cannot learn that it exists.

Nothing in agent-lore calls a model. A record changes only when the application makes a call, and every change is a new version.

## Consequences

- An adopter cannot forget to label: the default is untrusted.
- The MCP server, when it comes, takes its scope and trust from its configuration, never from the agent's arguments.
- Shared memory (a team's, an organisation's) can be built safely on top: copying a record into a wider scope is an application decision, and an untrusted record can be refused there.
- agent-lore will not summarise, merge or rewrite records by itself. An application that wants that writes the result as a new record or version.
