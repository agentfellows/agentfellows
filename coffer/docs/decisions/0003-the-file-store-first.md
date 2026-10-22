# ADR 0003: The file store first, managed stores next

- **Status:** Accepted
- **Date:** 2026-10-10

## Context

agent-coffer needs at least one store to be used at all. The intended stores are managed services with encryption at rest and machine identity. Setting one up is work that should not block learning how grants behave in a real application.

## Decision

We will ship `FileStore` first: a plain text file of `name = value` lines.

- It refuses a file its group or other users can read or write, and says to run `chmod 600`.
- It reads the file again at every read, so a changed secret takes effect without a restart.
- No error message ever includes a line's content, only the file and the line number.
- It is Unix only.

The documentation says plainly what it does not protect against: every program running as the file's owner can read it, and the secret is plaintext on disk. A managed store, starting with Google Cloud Secret Manager, comes next behind the same trait.

## Consequences

- Applications can adopt grants now and change the store later without changing their tool code.
- The file store is for development and a single machine its owner controls, and is described that way.
