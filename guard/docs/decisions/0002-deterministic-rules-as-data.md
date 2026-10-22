# ADR 0002: Deterministic rules, as data, checked against the run's own history

- **Status:** Accepted
- **Date:** 2026-10-11

## Context

Agents are told their limits in their instructions: do not mention people, do not invent facts, cite what you found. Models follow such instructions most of the time, and smaller models less often. Observed failures include a draft that tagged an account it was told not to, a draft that stated a like count belonging to a different post, and a draft that named a person its source never mentioned. Reviewing every output by hand catches these only when the reviewer compares the draft with its source.

Some limits can be decided without judgement: whether a text contains a handle, whether a link is one the agent was actually given, whether a number appears in the source. Others, such as whether a summary is fair, cannot.

## Decision

We will check tool calls before they run, with rules that are:

1. **Deterministic.** A rule is decided by the call's arguments and the calls the run has already made, with their results. No model, no network, no clock. The same inputs give the same verdict.
2. **Data.** A policy is a JSON list of rules, each of a known kind with an id. Applications store, show and change policies without code. A new kind of rule is added to the library, with tests, when a real need is not met by the existing kinds.
3. **About provenance, not just shape.** Besides patterns, lengths and call counts, a rule can require an argument to be a value an earlier call in the same run returned (`require_source`), and the numbers in a text to appear in that source (`numbers_from_source`). The verdict returns the source it matched, so the application can show it beside what the agent made.
4. **Explained.** A denial names the rule and gives a reason written for the agent, so it can correct the call. Rules may replace the reason with their own message.
5. **Stateless.** The application keeps each run's calls and passes them in. agent-guard keeps nothing.

Judgements that need a model, such as whether a summary is faithful, are out of scope.

## Consequences

- The same policy behaves the same with any model, so a cheaper model can be used with the same limits.
- Some invented details still pass: a made-up name or claim with no number in it. Showing the matched source beside the draft is what makes those visible to a human reviewer.
- The application must record results faithfully: a rule can only be as good as the history it is given.
