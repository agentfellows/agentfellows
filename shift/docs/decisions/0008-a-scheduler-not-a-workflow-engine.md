# ADR 0008: agent-shift schedules shifts; it is not a workflow engine

- **Status:** Accepted
- **Date:** 2026-10-08

## Context

Workflow engines such as DBOS, Temporal and Restate make arbitrary code durable: they record each step, and after a crash they replay the code and skip the steps already done. That is a large and difficult problem.

agent-shift does not run arbitrary code. Every shift is the same sequence, written by agent-shift: claim the wakes, ask the gate, run the executor, record the outcome. Everything agent-shift plans to do (merging, one shift per agent, deferral, waits, schedules, self-scheduling, pause, cancel, fair sharing) is a row with a state or a time.

Users will sometimes want a shift to do several things in a row, each of which must happen once: charge a card, send an email, update a record. Answering that inside agent-shift would turn it into a workflow engine.

## Decision

agent-shift decides when an agent runs. It does not make the agent's work durable step by step. That is the executor's concern.

An executor whose work has several steps that must each happen once uses a workflow engine of its own choosing inside the executor, with the shift's key as the workflow's ID. The key is the same on every attempt, so after a crash the engine resumes the workflow where it stopped instead of starting it again.

agent-shift will not add durable steps, replay, workflow versioning, forking or streams.

## Consequences

- agent-shift stays small enough to verify with crash, kill-point and stress tests.
- Users keep their choice of engine, or none: most executors start one agent session, and the key alone makes a repeat harmless.
- The documentation gains a section on multi-step work inside a shift, with an example.
- A feature request that needs replayed code is answered with this ADR.
