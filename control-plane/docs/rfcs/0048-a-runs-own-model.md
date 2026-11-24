# RFC 0048: A run's own model

**Status:** Proposed and built, 2026-11-24. Builds on [RFC 0043](0043-a-runs-own-tools-and-skills.md) (a run's own tools and skills) and the compute tiers.

## Summary

A run used its agent's model, or the model of a compute tier the caller named. An application whose lead agent chooses a model for each piece of work it hands out, a cheap one for gathering and a strong one for careful writing, had to make an agent or a tier per model. `POST /v1/runs` now takes `model` and `profile_id`: the run uses that model, served by that profile, in place of its agent's or a tier's.

## Design

- **The request:** `model` and `profile_id`, both or neither. With them the run's model and profile are those; its harness stays its agent's. They come before `tier`, which is refused beside them.
- **Checked:** the profile must be one of the project's; the model is the caller's to choose, as an agent's own is.
- **Recorded:** the run keeps its model and profile, as every run does, and `run.requested` records them.
- **No migration.**
