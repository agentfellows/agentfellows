# ADR 0001: Record decisions as ADRs

- **Status:** Accepted
- **Date:** 2026-10-16

## Context

agent-herald is infrastructure meant to be used by people who were not there when it was designed. Why it sends, holds or drops a notice matters as much as what it does, and the reasons are easy to lose.

## Decision

We will record each architectural decision as an ADR in `docs/decisions/`, in the lightweight Nygard format: context, decision, consequences. One decision per record, immutable once accepted, superseded rather than edited. Designs still being decided go in `docs/rfcs/` when there are any.

## Consequences

- Reviewers can see why the code is shaped the way it is.
- Code comments point to the governing ADR instead of repeating the reasons.
