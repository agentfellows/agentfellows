# RFC 0035: Every run admitted, on lanes, under limits

**Status:** Proposed and built, 2026-11-19. Builds on agent-shift's RFC 0003 (lanes and keyed limits).

## Summary

The server had two ways into a run. A wake went through agent-shift, which ran one shift per agent at a time under a cap. A run asked for directly (`POST /v1/runs`, a conversation's summary, a room's summary, the daily memory pass) went straight to the worker, which started every queued run, oldest first, with no limit. Each run of an agent also opened the agent's one named workspace, so two runs of one agent at once failed or waited. Nothing could say "this agent three at a time, a person first".

Now every run is admitted by agent-shift, on a lane, under limits:

1. **A lane is one piece of an agent's work,** such as one conversation (`chat:42`) or one recurring job (`routine:7`): runs on one lane run one at a time, and an agent's lanes run side by side. `POST /v1/runs` and `POST /v1/wakes` take a `lane` and a `priority`; a run's record shows its `lane`. A direct run with no lane has one of its own (`run:<id>`), so it waits for no other run, only for a place. A wake with no lane uses the agent's own lane, one at a time, as before.
2. **A direct run is queued behind its lane.** It is recorded `queued` as before, with `admitted` false, and a wake on its lane is written in the same transaction. When agent-shift starts the lane's shift, the shift admits the run (the worker may now start it) and follows it to its end, so the lane is held for as long as the run takes. A direct run is not merged with others (its shift is due at once), and is not held by the hours for woken work: it passed its pre-flight when it was asked for. Only an update on its way holds it back; the kill switch ends it where it waits, and a refused shift ends it as refused.
3. **Limits:** every run falls under its agent's key and its project's key (`project:<id>`). `FELLA_AGENT_PLACES` sets how many of one agent's runs run at once (default: no limit of its own) and `FELLA_MAX_RUNS` how many across the server (default 16). Rooms and wakes a person waits on are priority 3, so they start first when places are short.
4. **A workspace of each run's own,** fresh and thrown away after it. What lasts lives outside it: memory, outputs, the project's files.
5. **Rooms, briefs and escalations each have a lane:** `room:<id>`, `brief:<id>`, `escalation:<id>`.

## Compatibility

Schema version 42 only adds `runs.admitted` (default true) and `runs.lane`, so a release before it starts every queued run, as it always did. Runs a shift asks for are admitted when they are written. The worker needs agent-shift's runtime running beside it, as `fella-server serve` always starts it.

## Not built

Limits set through the API (a project's own number, a model's), and a run's waiting reason in its record: next, with the application that sets them. A saved copy of a lane's workspace, for work that needs files across runs.
