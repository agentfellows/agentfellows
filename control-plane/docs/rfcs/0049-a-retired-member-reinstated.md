# RFC 0049: A retired member reinstated

**Status:** Proposed and built, 2026-11-25.

## Summary

Retiring a member was for good: `PUT /v1/members/{id}/status` refused any change from `retired`. An application that retired its agents in one change of plan, and then changed its mind, could only make new members with new ids, losing the history, settings, memory and budgets kept under the old ones. Setting a retired member `active` now reinstates it.

## Design

- **The request:** `PUT /v1/members/{id}/status` with `status: "active"` on a retired member. Recorded as `member.reinstated` with the reason.
- **Only to active.** `paused` on a retired member is refused; reinstate it first.
- **What comes back:** the member starts runs again, under the same settings, grade, budgets and memory scope. What retiring ended stays ended: it leads no group until a group names it again, and its stopped runs stay stopped.
- **The tree's rules** are checked as for any change, so a member whose manager is retired is refused with that problem; the application moves it first.
- **No migration.**
