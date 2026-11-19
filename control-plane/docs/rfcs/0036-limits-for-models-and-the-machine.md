# RFC 0036: Limits for models and the machine, and why a run waits

**Status:** Proposed and built, 2026-11-19. Builds on [RFC 0035](0035-every-run-admitted.md) and agent-shift's RFC 0003 (lanes and keyed limits).

## Summary

RFC 0035 admitted every run under its agent's limit and its project's, and left two things for the application: setting limits of its own, and knowing why a run waits. A model on the machine itself, served by Ollama, answers one request at a time and slows every run when it is given several; a model behind an API takes many. A machine short of memory should start nothing more. And a person looking at a run that has not started should be told why.

1. **Every run falls under its provider profile's key,** `profile:<id>`, beside its agent's and its project's. A run asked for directly takes the profile it was given; a woken run, the agent's own (or its tier's), chosen when the wake is written. An application holds a local model to one run at a time with `PUT /v1/limits/profile:<id>` and `{"places": 1}`, and an agent on another profile runs beside it.
2. **Limits through the API:** `GET /v1/limits`, `PUT /v1/limits/{key}`, `DELETE /v1/limits/{key}`, under the scopes `wakes:read` and `wakes:write`. A project sets only its own keys: `project:<its id>`, `agent:<one of its agents>`, `profile:<one of its profiles>`. Each change is recorded as `limit.set` or `limit.removed`. Runs already going carry on; the next that does not fit waits.
3. **The machine's key.** Every run also falls under `machine`, which only the server sets. Every 15 seconds the server reads how much of the machine's memory is free, out of 100 (`kern.memorystatus_level` on macOS, `MemAvailable` on Linux). Below `FELLA_MIN_FREE_MEMORY` (default 10; 0 turns it off) it holds `machine` to the runs going then, so they carry on and none starts; once free memory is 5 points above the floor again, it removes the limit.
4. **Why a run waits.** A queued run not yet admitted carries `waiting_for`: `lane` while the run before it on its lane is still going, or the full limit as agent-shift names it, such as `agent:<id> 3 of 3`, `profile:<id> 1 of 1` or `machine 4 of 4`. `GET /v1/runs?status=queued` lists the runs waiting, each with its reason.

## Rates

A posting account's rate is not a limit on runs: it is on the action. Connections already hold their actions to a number a minute and a day, counting agents' and applications' calls together (RFC 0016), and the Bluesky client keeps to Bluesky's own limits. Nothing changes there.

## Compatibility

No schema changes. Runs and lanes from before this keep the keys they were given; the next wake of a lane gives it the new ones. A woken run whose application prepares it with another model is counted under the agent's own profile.

## Not built

A limit per model name across profiles, and limits on an API model's tokens a minute: a provider's own rate limits answer that, and a run that meets one retries.
