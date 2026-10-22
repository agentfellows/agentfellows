# ADR 0003: Loops, and asking to stop a run

- **Status:** Accepted
- **Date:** 2026-10-17

## Context

An agent can get stuck: it calls the same tool with the same arguments again and again, or it keeps trying a call a rule refused, and each try costs money and time. ADR 0002 decides each call by the run's own history, but the history held only the calls that ran, so a rule could not see that an agent had been refused before, and nothing could tell the application that refusing again was pointless.

## Decision

We will add three general features.

- **`max_repeats`:** the same tool with the same arguments, getting the same answer, may be called at most `times` times in a row in a run. Arguments and answers are compared as JSON values, so key order does not matter. A call whose answer changed, such as a list read again after an update or a task started again after it was sent back, is not a loop: the agent learned something. A failed call has no answer, so the same failing call repeated is a loop.
- **The tool `*`** on `max_calls` and `max_repeats`, for every tool: `max_calls` then limits all of a run's calls together, and `max_repeats` catches a loop in any tool. `except` lists tools such a rule leaves out: starting the same task again after it was sent back is a fair retry, not a loop. Other rules read a tool's own arguments, so they keep naming one tool.
- **Refused attempts in the history, and `stop_after`.** A `Call` carries `refused_by`, the id of the rule that refused it. Limits and sources count only the calls that ran. Any rule may take `stop_after: n`: its nth refusal in a run is a `Deny` with `stop: true`, and the application ends the run. agent-guard still keeps no state; the application keeps the attempts it was refused.

## Consequences

- An application can cap a run's calls, catch loops and end runs that will not recover, all as data.
- `Call` and `Verdict::Deny` gain a field each. Applications building them as struct literals use `Call::ran` and `Call::refused`, or name the new field; the API may change before v0.1.0.
- What "stop" means is the application's: ending a session, revoking its grants, telling someone.
