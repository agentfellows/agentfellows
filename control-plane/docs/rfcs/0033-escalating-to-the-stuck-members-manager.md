# RFC 0033: Escalating to the stuck member's manager

**Status:** Proposed and built, 2026-11-17. Builds on [RFC 0004](0004-escalation-policies.md) (escalation policies).

## Summary

An escalation's steps can wake a member by name, the lead of the group whose work is stuck, the member that lead answers to, senior members by grade, or people. A project that organises its agents by who answers to whom, rather than by groups and leads, has no step for the one who should hear first: the stuck member's own manager.

This RFC adds one target:

- `{"kind": "manager"}` wakes the member the stuck member answers to (`manager_id`), whatever group either is in.

## When there is none

An escalation that names no member, or whose member answers to no one, cannot reach the step. It is passed over with the reason, "the work is no member's" or "the member answers to no one", as a group with no lead is today, and the policy goes on to its next step.

## Not in this RFC

- **The default policy.** It stays the group's lead, then the people. An application sets its own.
