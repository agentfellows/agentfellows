# RFC 0025: Briefs: a team of agents carries a request to a proposal

**Status:** Accepted, 2026-11-09; built: steps 1, 2 and 4, and step 3 with step 1 (a returned proposal wakes the lead). Builds on [RFC 0001](0001-server-and-api.md) (the organisation: roles, grades, groups and leads), [RFC 0006](0006-wake-hours-caps-and-schedules.md) (wake hours and caps), [RFC 0011](0011-deciding-with-or-without-a-passkey.md) (proposals), [RFC 0021](0021-agents-talking-to-each-other.md) (agent-post in the server, rooms) and agent-shift's RFC 0001.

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

## As built

Step 1, on 2026-11-09. A person opens a brief (`POST /v1/briefs`, a person's session only, `brief.opened`) with its lead, up to eight members, a budget (2 US dollars) and a number of runs (12) unless given; the lead is woken at once with the label `brief:<id>`. Its records are the server's own (schema version 33): `briefs`, `brief_pieces` and `brief_entries`, the last its history as typed entries (the request, what a person said, a plan, a piece sent back, a result, a piece that could not be done, a proposal, a decision, a stop, a note) rather than an agent-post room's messages, since a brief's history is records a person and a run read in order, not a conversation; `GET /v1/briefs/{id}/entries` reads them.

A brief's runs are given its tools whatever their agents' settings, since they act on that brief alone (`gateway::tools_of`): the lead `brief_plan` (pieces, each waking its assignee), `brief_assign` (a piece sent back, to the same member or another, with a note), `brief_propose` and `brief_result`; a member `brief_result`, for its own pieces only. `brief_propose` is refused while a piece is being worked on. Each run is given the brief in place of a conversation (`briefs::context`): the request, the team, the spend, the plan with each piece's state, the results (all to the lead, a member's own to it), and what people said. A member's run that ends with its piece still open hands in its answer as the result, or marks the piece as one it could not do, which wakes the lead, so a lead never waits on a run that is over.

The person decides the proposal on the brief itself (`POST /v1/briefs/{id}/decide`, `brief.decided`): approve ends it done; return needs a comment, which wakes the lead. This is a person's session, not RFC 0011's passkey proposal, since a proposal here is a document to read and answer, not an action the server takes. A person may say something (`POST /v1/briefs/{id}/entries`, `brief.posted`), which wakes the lead unless a proposal waits, and stop the brief (`brief.stopped`). Before each wake the brief's spend and runs are checked: past either, it stops with the reason. A brief's shifts are not held by wake hours, as a room's are not; when the switch for woken work or a cap holds one, the brief gets a note.

Steps 2 and 4, on 2026-11-10 (schema version 34). A brief may wait on a person, state `waiting`, with `waiting_for` saying why. The lead asks with `brief_ask`, a question only the person can answer; the brief waits, and the person's answer (`POST /v1/briefs/{id}/entries`) puts it back to work and wakes the lead. A lead's run that ends having handed out nothing, asked nothing and proposed nothing, with no member's piece being worked on, would leave nothing to wake the brief again: the lead is woken once more and told so, and the second time in a row the brief waits on the person instead, recorded as `brief.stuck`. A run is the lead's step when the lead added an entry since the run began.

The person who opened the brief is told, as one notice cleared by their answer, decision or stop: `brief.proposed`, `brief.asked`, `brief.stuck`, and `brief.stopped` when its budget or runs stop it, each linking to `/briefs/<id>`.

A lead may hand a piece to the head of another department, the lead of a group other than its own, by name or id: the head joins the brief, recorded as `brief.joined` with a note, and the lead's run is told who those heads are. A head reaches no further than that: its own group's members are reached through it, by its own briefs.

`brief_ask`'s question and a stuck brief's reason are among what the lead's run is given; the brief's tables are granted to the server's role, and a test fails for any table that is not.
