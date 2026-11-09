# RFC 0025: Briefs: a team of agents carries a request to a proposal

**Status:** Accepted, 2026-11-09; not built. Builds on [RFC 0001](0001-server-and-api.md) (the organisation: roles, grades, groups and leads), [RFC 0006](0006-wake-hours-caps-and-schedules.md) (wake hours and caps), [RFC 0011](0011-deciding-with-or-without-a-passkey.md) (proposals), [RFC 0021](0021-agents-talking-to-each-other.md) (agent-post in the server, rooms) and agent-shift's RFC 0001.

## Summary

A room (RFC 0021) is a conversation: a person says something and each agent in it answers once. That suits talking, not work. "Plan the launch of our product: audience, message and a low-cost campaign" needs a researcher to find the audience, an analyst to cost the channels and a writer to draft the message, each building on the others, with something at the end a person can approve.

Agents left to talk freely do not get there: each answers every message, they repeat and contradict one another, nothing says when it is finished, and every message costs a run. This RFC adds **briefs**: a request a person gives a team, carried by one **lead** who plans it, hands out pieces that run in parallel, decides after each result, and ends with a **proposal**.

## What others found

| System | Shape | Taken here |
|---|---|---|
| Microsoft's Magentic-One | An orchestrator keeps a task ledger (plan, facts) and a progress ledger (done, stuck, who next) | The plan, the progress check, stuck detection |
| Anthropic's multi-agent research system | A lead splits the work; workers run in parallel; the lead combines | Parallel pieces, one lead combining |
| AutoGen's group chat | A selector picks the next speaker, one at a time | An agent speaks when addressed |
| MetaGPT, ChatDev | Roles in a fixed order, each output the next input | Clear hand-offs |
| Cognition, "Don't build multi-agents" | Free chat loses context and contradicts itself | No free-for-all |

## The proposal

### A brief

`POST /v1/briefs` with the request, and optionally its lead, the members who may work on it, its budget and files. A brief has a lead: the member named, or the lead of the group named. The application marks which roles may lead (`leads` on a role, RFC 0001's records); a member whose role may not lead is refused.

### How it runs

1. **The lead plans.** Its first run is given the request and writes the plan with `brief_plan`: the pieces, who does each, what done looks like. The plan is kept, with each change, on the brief.
2. **Pieces run in parallel.** `brief_assign` wakes one member for one piece, through agent-shift, with the label `brief:<id>`. A member is woken for its own pieces only, never for every message.
3. **The lead decides after each result.** A member ends its piece with `brief_result`: the result, or that it cannot do it and why. That wakes the lead; results that come together wake it once (agent-shift's merge). The lead hands out another piece, asks one member to check another's result, asks a person with `brief_ask` (held as a proposal, RFC 0011), or finishes.
4. **Finishing is a proposal.** `brief_propose` holds the result as a proposal for a person. Approved, the brief is done; returned with a comment, the lead is woken with it.

The request, the plan, the results and the lead's messages are kept in an agent-post room of the brief, `brief:<id>`, which a person of the project may read. Each run is given the request, the plan and the results so far, newest first within a budget, as a room run is given its room.

### Where it stops

| Way out | When |
|---|---|
| Done | The lead proposes |
| Stuck | Two lead runs with no result arrived and the plan unchanged: the brief waits on a person, with a notice of what is missing |
| Budget | The brief's money or its number of runs is spent (2 US dollars and 12 runs unless the request says): it stops, with a notice |
| A person | `POST /v1/briefs/{id}/stop`, or a message to the lead |

A brief waiting on a person spends nothing.

### At the same time

One run at a time per agent (agent-shift); different agents in parallel up to the server's shifts; one lead a brief, its wakes merged; nobody woken by a message not sent to them. A brief is asked for by a person, so its shifts are not held by wake hours unless the request says so (as a room's, RFC 0021 as built); the switch for woken work, its caps and budgets hold it.

### Records

`brief.opened`, `brief.planned`, `brief.assigned`, `brief.result`, `brief.asked`, `brief.proposed`, `brief.decided`, `brief.stopped` in the audit chain, with sizes, never text.

## Steps

1. **Briefs, the tools and the room.** Exit: a lead plans, two members post results, the lead proposes.
2. **The four ways out.** Exit: a brief over budget stops with a notice; one stuck waits on a person.
3. **Returned proposals.** Exit: a returned plan comes back changed.
4. **Other groups through their leads** (RFC 0021 step 3's rules). Exit: a lead's piece for another group goes to that group's lead.

## Not done

Agents opening briefs, briefs within briefs, briefs on a schedule.
