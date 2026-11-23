# RFC 0047: A prepared run's own tools and skills

**Status:** Proposed and built, 2026-11-23. Builds on [RFC 0006](0006-wake-hours-caps-and-schedules.md) (the shift hook) and [RFC 0043](0043-a-runs-own-tools-and-skills.md) (a run's own tools and skills).

## Summary

RFC 0043 lets a run asked for directly be given fewer tools and skills than its agent has. A run the shift hook answers for a shift could not: the hook named its task, labels, budget and tier only, so a woken run always had all of its agent's tools. An application that wakes an agent only to carry one piece of work on, such as a lead agent reading a child's answer, paid for every tool's definition in every request. The hook's answer may now give each run `tools` and `skills`.

## Design

- **The answer:** each run in the hook's `runs` may carry `tools` and `skills`, lists of names, as `POST /v1/runs` takes them (RFC 0043). Left out, the run has all of its agent's, as before.
- **Checked as for any run:** each must be one of its agent's; one that is not fails the shift, which is tried again, as any shift whose run cannot be asked for.
- **A plain shift** (no hook) is unchanged.
- **No migration.**
