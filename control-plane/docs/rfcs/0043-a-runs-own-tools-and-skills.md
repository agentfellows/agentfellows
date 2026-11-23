# RFC 0043: A run's own tools and skills

**Status:** Proposed and built, 2026-11-23. Builds on [RFC 0040](0040-an-agents-skills.md) (an agent's skills) and [RFC 0041](0041-child-runs.md) (child runs).

## Summary

An application's lead agent splits a task and gives each piece to a run. One piece needs only web search; another only the files tool. Today every run of an agent has all of that agent's tools and skills, so an application that wants a run with fewer has to make an agent for each mix. With this RFC a run may be asked for with `tools` and `skills`, each one of its agent's: the run has those alone, in its sandbox and at the gateway. A run is never given a tool or skill its agent does not have.

## Design

- **Asking:** `tools` and `skills` on `POST /v1/runs`, lists of names. Each must be one of the agent's tools, or one of its skills, at its current settings; any other is refused with 400 naming it. Either may be left out: the agent's own apply.
- **What the run has:** the gateway lists and lets it call the tools it was given, with the agent's own rules (ask first) on each; a tool it was not given is not listed and its call is refused as any tool the agent lacks. Its session is given the skills named, read from the project's files as RFC 0040 reads them.
- **Recorded:** `tools` and `skills` on the run, null when the agent's applied, and in `run.requested`'s data when given.
- **Children** are given their own: a child's tools are its own agent's, or those it was asked for with, never its parent's.
- **Migration:** version 47 adds `runs.own_tools` and `runs.own_skills`. Only adds, so `OLDEST_READER` stays 35.

## What is not in this RFC

Giving a run a tool its agent lacks. An application that composes runs from many tools makes an agent that holds them all and gives each run the few it needs; which run may have which is the application's rule.
