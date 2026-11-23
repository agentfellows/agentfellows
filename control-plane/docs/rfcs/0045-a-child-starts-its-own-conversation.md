# RFC 0045: A child starts a conversation of its own

**Status:** Proposed and built, 2026-11-23. Changes one rule of [RFC 0041](0041-child-runs.md) (child runs). Builds on [RFC 0014](0014-conversations.md) (a run's conversation).

## Summary

A child run carried every label of its parent's, its `thread:` label among them. The server gives a run the earlier runs of its agent with the same `thread:` label as a conversation (RFC 0014), so a child of a lead's run in `thread:chat` was given its own agent's last exchanges in that agent's chat, and each later child of the same agent was given the children before it. A child is a fresh piece of work: it now starts with no conversation, unless it is given a thread of its own.

## Design

- **Labels:** a child's labels are its parent's, then its own, as RFC 0041 says, except the parent's `thread:` label, which is not passed down, as the labels the server adds to a woken run (`woken`, `shift:...`) are not. Every other label (a chat's budget label, `private`) still is.
- **A thread of its own:** a child asked for with a `thread:` label among its own labels keeps it, and is given that thread's conversation.
- **The parent's wake:** unchanged. It carries the parent's labels, its `thread:` label among them, so the parent's agent picks the work up in its own conversation.
- **No migration.**

## Why

A lead agent gives each child a sharp task and the material it works from. A conversation it did not ask for, the child agent's chat with someone else or an earlier child's work in another chat, costs tokens and can steer the child away from its task.
