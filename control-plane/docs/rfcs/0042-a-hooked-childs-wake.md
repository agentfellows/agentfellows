# RFC 0042: A child's wake in a project with a shift hook

**Status:** Proposed and built, 2026-11-23. Builds on [RFC 0041](0041-child-runs.md) (child runs) and [RFC 0006](0006-wake-hours-caps-and-schedules.md) (wakes that prepare, the shift hook).

## Summary

When a child run ends, RFC 0041 wakes its parent's agent with a task saying how the child ended, and the server runs that task. An application that keeps its own limits on every run it starts, a budget for the month or for one conversation, never sees that woken run before it starts. In a project with a shift hook, the child's wake now prepares: the hook is asked what to run, given the task the server would have run, and the application answers the run under its own limits, or skips it.

## Design

- **Which wake prepares:** a child's end wakes its parent's agent as RFC 0041 says. When the project has a shift hook (`PUT /v1/shift-hook`), that wake has `prepare: true` and no task. Without a hook, nothing changes: the wake carries the task and the server runs it.
- **What the hook is given:** the wake as any prepared wake: its key `run:<child>:ended`, the parent's labels, and `data` naming the parent, the child and the outcome, with `task`, the text the server would have run: which run ended, how, its task and its answer.
- **What the hook answers:** the runs to ask for, each with its own task, labels and budget, or `skip` with why, as for any shift that prepares. The woken run goes on the parent's lane, as before.
- **Nothing else changes:** the wake's key, lane, priority and "a person waits on it" are RFC 0041's. A child stopped with its parent, or whose parent was stopped, still wakes no one.
- **No migration.**

## What is not in this RFC

A setting per agent or per run to choose between the two: a project that has a hook has said it decides its shifts.
