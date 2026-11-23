# RFC 0046: A tree goes on after its parent ends

**Status:** Proposed and built, 2026-11-23. Changes one rule of [RFC 0041](0041-child-runs.md) (child runs).

## Summary

RFC 0041 refused a child under a parent that had ended. A lead agent's run usually ends as soon as it has started its children, and is woken with each one's answer; to start the next step it had to be woken, read the answer and ask again, a whole run of the lead between two steps that need no decision. Now an application may ask for a child under a parent that has ended, so it can start the next step itself when the last one ends, in the same tree. Only a stopped parent is refused.

## Design

- **Asking for a child:** `parent_run_id` on `POST /v1/runs` names a run of the same project that was not stopped. One that has ended otherwise (`done`, `error`, `budget`, `time`, `breaker`, `lost`) may be given children; one that ended `stopped` is refused with 400, "a stopped run starts no children". Trees still go at most three deep.
- **The tree:** a child under an ended parent is in its tree as any other: it carries the parent's labels (but its `thread:`, RFC 0045), its cost adds to the parent's `tree_cost_usd`, and stopping the parent, which works on an ended run, stops it.
- **Its end:** wakes the parent's agent as every child's does (RFC 0041). An application that started the next step itself answers that wake's shift with `skip` (RFC 0042) when it has nothing for the parent's agent to do.
- **No migration.**

## Why

Each run of a lead agent reads its instructions, its tools and the conversation again. Between two steps where the second only needs the first's answer, that run decides nothing; the application can hand the answer on and wake the lead once, at the end.
