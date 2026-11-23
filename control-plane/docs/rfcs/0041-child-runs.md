# RFC 0041: Child runs

**Status:** Proposed and built, 2026-11-23. In a project with a shift hook, the parent's wake prepares since [RFC 0042](0042-a-hooked-childs-wake.md); the wake is its parent's kind of work since [RFC 0044](0044-a-childs-wake-is-its-parents-kind-of-work.md); a child starts a conversation of its own since [RFC 0045](0045-a-child-starts-its-own-conversation.md); a tree goes on after its parent ends since [RFC 0046](0046-a-tree-goes-on-after-its-parent-ends.md). Builds on [RFC 0035](0035-every-run-admitted.md) (runs on lanes) and [RFC 0006](0006-wake-hours-caps-and-schedules.md) (wakes and their hours).

## Summary

A run may start other runs. An application whose lead agent splits a task, say one run to find three sources and one to write the post, asks for each piece as a child of the lead's run. The child records its parent, carries the parent's labels so the budgets that hold the parent hold it too, and adds its cost to the parent's tree. Stopping a run stops every run below it. When a child ends, its parent's agent is woken on the parent's lane with how the child ended and what it answered. The parent's run need not wait open for that: it may end, and its agent picks the work up again when it is woken.

## Design

- **Asking for a child:** `parent_run_id` on `POST /v1/runs`, a run of the same project that has not ended. A run that has ended starts no child; one under a parent that is not the project's, or has ended, is refused with 400. Since [RFC 0046](0046-a-tree-goes-on-after-its-parent-ends.md) only a parent that was stopped is refused. Trees go at most three deep: a run, its child and its child's child.
- **What a child is given:** its own agent, task, budget, lane and limits, as any run, held by the same pre-flight. Its labels are its parent's own, then its own, at most 10 together, so a budget on `chat:7` counts what the chat's children spend. The labels the server adds to a woken run (`woken`, `shift:...`) are not passed down, nor, since [RFC 0045](0045-a-child-starts-its-own-conversation.md), the parent's `thread:` label.
- **Recorded:** `parent_run_id` on the run, and in `run.requested`'s data when there is one. `GET /v1/runs?parent_run_id=<id>` lists a run's children.
- **Cost:** `tree_cost_usd` on every run, what it and every run below it have cost; a run with no children has its own `cost_usd`. Each run's own budget is still its own: the tree has no budget of its own beyond the labels' budgets.
- **Stop passes down:** a run that ends `stopped`, by `POST /v1/runs/{id}/stop`, the kill switch or its session, stops every run below it that has not ended, each `run.stopped` with the reason "its parent run <id> was stopped". `POST /v1/runs/{id}/stop` on a run that has already ended still stops what is below it: a parent often ends while its children go.
- **The parent is woken:** when a child ends `done`, `error`, `budget`, `time`, `breaker` or `lost`, or is stopped on its own, its parent's agent is woken on the parent's lane, once per child (the key `run:<child>:ended`), with the parent's labels and a task saying which run ended, how, its task and its answer, at most 12,000 characters of it. The wake's data names the parent, the child and the outcome. A person or an application began the work, so the hours for woken work do not hold the wake; the switch and the caps did, until [RFC 0044](0044-a-childs-wake-is-its-parents-kind-of-work.md) made the wake its parent's kind of work. If the parent is still going, the wake waits behind it on its lane. A child refused at the start wakes no one, as its caller has the answer; a child stopped with its parent, or whose parent was stopped, wakes no one.
- **Migration:** version 46 adds `runs.parent_run_id`, a reference to the parent, with an index. Only adds, so `OLDEST_READER` stays 35.

## What is not in this RFC

Which agent a child should be, how many children a run may have at once (an application keeps that with the limits of RFC 0036 and its own lanes), a budget for a whole tree, and a wake that stops when its parent is stopped after the child ended: the wake has then already been sent.
