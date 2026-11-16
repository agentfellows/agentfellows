# RFC 0030: How hard an agent thinks

**Status:** Proposed and built, 2026-11-16. Builds on [RFC 0001](0001-server-and-api.md) (the server and its API) and agent-workspace's RFC 0020 (a session's effort).

## Summary

An agent's settings name its model, its harness, its budget and its tools, but not how hard its model thinks. Claude's current models no longer take a thinking budget: how much they think, and so how long a run takes and what it costs, is set by one field of each request, `output_config.effort`. Each harness sends its own. A project that wants a quick, cheap support agent beside a slow, careful planner has no say.

This RFC adds one setting:

- `effort`: `low`, `medium`, `high`, `xhigh` or `max`, the Messages API's own words. Absent, as for every agent saved before, leaves it to the harness.

## How it reaches the model

- The setting is kept with the agent's other settings, in each revision, and checked when the agent is saved: any other word is refused with the five allowed.
- A run's session manifest carries it as `agent.effort`. agent-workspace's gateway writes it into every model request the session makes, whatever the harness, and overrules a harness's own.
- Only a model that takes the field is sent it. An older Claude model refuses it, and a model that is not Claude does not know it: their requests go unchanged. A model with fewer levels is sent the nearest one below. The table of models is agent-workspace's, so it is kept in one place.

## Not in this RFC

- **A project default.** An application that wants every new agent to start at one effort sets it when it makes the agent.
- **Effort per tier.** A tier's `thinking` flag is still recorded and not passed on; a later RFC may turn it into an effort.
- **Changing effort within a run.** One run, one effort.
