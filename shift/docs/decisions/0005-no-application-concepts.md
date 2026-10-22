# ADR 0005: No application concepts in the core; the gate and executor are the application's

- **Status:** Accepted
- **Date:** 2026-10-06

## Context

Applications that coordinate agents differ in who may wake an agent, what a run costs, where an agent runs and what its work means. If agent-shift encoded any of that, it would fit one application and get in the way of every other.

## Decision

An agent is an opaque identifier. A wake's reason is opaque data. agent-shift knows nothing about budgets, permissions, organisations, models or sandboxes.

The application supplies two functions:

- **The gate**, asked before every shift: run, refuse with a reason, or try again at a given time.
- **The executor**, which runs the agent for a shift and reports its outcome. It receives a key per shift and must make a repeated call harmless.

## Consequences

- The same library serves a support desk, a fleet of coding agents and a team of agents with a manager.
- agent-shift is not a safeguard on its own. A gate that always allows makes it a scheduler. The documentation must say so.
- Common gates and executors (a budget check, a call to a sandbox service) belong in examples or separate packages, not in the core.
