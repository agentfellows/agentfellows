# RFC 0004: Escalation policies

**Status:** Accepted, 2026-10-24, every question answered as recommended; built on 2026-10-24, but for the time to act starting again whenever the work moves, which waits for the server to know when work moves. Step 5 of [RFC 0001](0001-server-and-api.md): "each kind of stuck work follows its policy's steps, targets and repeats to a person, and ends when the work moves."

## Summary

Stuck work becomes one escalation per stuck thing, raised in the transaction that noticed it. A policy, held as data, says who hears of it, step by step: an agent such as the group's lead, woken to act on it, then a person, told through a notice, each step with a time to act before the next. It ends when the work moves, a target answers, or a person marks it seen. Agents are woken through agent-shift and people told through agent-herald, both run inside `fella-server`, which an application built on the server then needs to bring neither.

## Why

Agents that run on their own get stuck without anyone watching: a run that fails every time, a guardrail that keeps stopping one, a proposal nobody decides, work an application keeps sending back. Each needs someone to hear of it, the right someone first, and a person in the end if nobody acts. Every application would otherwise write this chain, its timers and its "is it still stuck?" checks again.

## What is stuck

An escalation has a **kind**, a **subject** (what is stuck: a run's agent, a proposal, or something of the application's, by its id), a title and a reason a person can read, a link into the application, and the group and member whose work it is. One open escalation per kind and subject: seeing the same stuck thing again changes nothing.

| Kind | Raised by | When |
|---|---|---|
| `errors` | the server, as a run ends | an agent's last runs ended in `error`, as many in a row as the project's limit (2) |
| `breaker` | the server, as a guardrail stops a run | once per run stopped |
| `proposal` | the server's timed check | a proposal pending longer than the project's limit (24 hours), before it expires |
| anything else | the application, `POST /v1/escalations` | its own conditions: a story sent back three times, work blocked for a day, a schedule that paused itself |

It ends, recorded as `escalation.ended` with why, when:

- **the work moves:** the agent's next run ends `done` (`errors`), the proposal is decided or expires (`proposal`), or the application says so (`POST /v1/escalations/{id}/end`, or by subject);
- **a target answers:** an agent through the tool `escalation_answer` with a sentence, a person through the API;
- **a person marks it seen.**

## Policies

A policy is data: steps, each a target and how long it has to act, and how many times to start again from the first step.

```json
{
  "name": "Lead, then the person",
  "steps": [
    { "target": { "kind": "group_lead" }, "act_within_hours": 24 },
    { "target": { "kind": "person", "urgent": true } }
  ],
  "repeats": 0
}
```

- **Targets:** a member, the group's lead, the lead's manager, any member of a grade at or above a level, or a person: one named, or the project's people. A target that names an agent wakes the agent; one that names a person tells them.
- **Skipped when it cannot act:** a target is passed over, with why on record, when there is no such member, when it is the agent whose work is stuck, or when its run would be held (a group paused, the kill switch, its budget spent). A proposal's escalation skips agents: only a person decides one.
- **Time to act** starts when the target is woken or told, and starts again whenever the work moves. When it passes, the next step takes the escalation, recorded as `escalation.stepped`. After the last step, a repeat starts from the first; with none left, it stays with the last target until it ends.
- **Rules choose the policy:** by kind and by group, the first that matches; otherwise the project's default. A new project's default is the one above, and with no groups, every step is its person.

## Delivery

- **An agent** is woken through agent-shift, which the server now runs: a wake keyed by the escalation and its step, so two sightings start one run, through the same pre-flight as every run. The run's task names the escalation, what is stuck and why, and the agent is given `escalation_answer` for it. A wake the gate refuses moves the escalation on at once.
- **A person** is told through agent-herald, which the server now runs: a notice in the escalation's transaction, keyed by the escalation, with its severity (`urgent` when the step says so), the person's quiet hours and digest as herald's rules, and acknowledged when the escalation ends. The application reads them from the feed, `GET /v1/notices/feed`, which waits until there is one, and shows them as it likes.

agent-shift and agent-herald keep their own schemas, installed by `fella-server migrate` with the server's, and their workers run beside the API. This is also how the server will wake agents on schedules and tell people of other things (a budget nearly spent, a proposal waiting), each later and through the same two.

## The API

- `GET /v1/escalations` (open, or by status, kind, subject) and `GET /v1/escalations/{id}` with its steps so far: `escalations:read`.
- `POST /v1/escalations` raises one of the application's kinds; `POST /v1/escalations/{id}/end` ends one with why; `POST /v1/escalations/{id}/seen`: `escalations:write`.
- `GET` and `PUT /v1/escalation-policies`, the policies and their rules; `GET` and `PUT /v1/escalation-limits`, the server's own kinds' limits: `policy:read`, `policy:write`.
- `GET /v1/notices/feed` and `POST /v1/notices/{id}/seen`: a person's session, for the person's own notices.

Every change is in the audit chain: `escalation.raised`, `escalation.stepped` (with the target, or why it was skipped), `escalation.answered`, `escalation.ended`, `escalation_policy.set`.

**Exit:** an agent's runs failing twice raise an escalation that wakes its group's lead; the lead's time passing takes it to the project's person as an urgent notice in the feed; a policy with a repeat starts again; the agent's next good run ends it and acknowledges the notice; a proposal waiting past its limit goes to a person and never to an agent; and an application's own kind follows the same policy.

## An application with departments

A department is a group, its head the group's lead; the head's time and the jump to the owner are the default policy. The kinds such an application keeps for its own work (sent back, blocked, a standing schedule paused) are raised through the API until work itself is the server's (step 6).

## Not in this RFC

- Rotas of people on call, and channels beyond the feed (push, email, chat): herald's adapters, later.
- Work's own stuck kinds raised by the server: with work, in step 6.
- Waking agents on schedules and events generally, beyond escalations: next, through the same agent-shift.

## Questions

Answered on 2026-10-24, each as recommended: agent-shift and agent-herald run inside the server; the default policy is the lead for 24 hours, then the person, urgently; the limits are two errors in a row and a proposal pending 24 hours, set per project; the feed comes first.

1. **agent-shift and agent-herald inside the server,** or escalations delivered to the application by webhook for it to wake and tell? Recommended: inside, as RFC 0001 says; an application then needs neither, and the same two serve schedules and other notices next.
2. **The default policy: the group's lead for 24 hours, then the person, urgently, no repeats?** Recommended: yes, as an application with departments works today.
3. **Limits:** two errors in a row, a proposal pending 24 hours? Recommended, each set per project.
4. **The feed first, other channels later?** Recommended: the application shows its people the feed, as herald's ADR 0004 chose.
