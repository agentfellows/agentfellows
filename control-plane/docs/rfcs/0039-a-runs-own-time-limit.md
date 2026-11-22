# RFC 0039: A run's own time limit, and runs that ran out of time

**Status:** Proposed and built, 2026-11-22. Builds on [RFC 0001](0001-server-and-api.md).

## Summary

An agent's settings give every run of it one time limit, `run_minutes`. An application that sees a run stopped at that limit could not ask for the same work again with more time, short of changing the agent's settings for every run after it. And the run said only `error`, with "the session ended: expired" as its reason, so the application had to read words to tell a run that ran out of time from one that failed.

## Design

- **`POST /v1/runs` takes `run_minutes`,** 1 to 240, in place of the agent's time limit for that run only. Outside that range the request is refused with 400. The run keeps it (`run_minutes` on the run, `null` when the agent's applied), the session is given it as its duration, and `run.requested` records it when it was given.
- **A run whose session ran out of time ends as `time`,** with the reason "the run reached its time limit". agent-workspace ends such a session as `expired`; before this it became `error`.
- **`time` counts with `error` toward an agent's runs that keep failing** (RFC 0004): neither run finished. The stuck reason now says the runs did not finish, rather than that they ended in error.
- Schema version 44 adds `agent_runtime.runs.run_minutes` and widens the outcomes. Both only add, so `OLDEST_READER` stays 35; an older client reads `time` as an outcome it does not know.
- The Rust client has `NewRun::run_minutes`, `Run::run_minutes` and `Outcome::Time`; the TypeScript SDK's types are regenerated.

## Not in this RFC

- Raising an agent's time limit after a run ran out of time: that is the application's to offer, with a run of its own time limit.
