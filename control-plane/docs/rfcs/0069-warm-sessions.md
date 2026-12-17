# RFC 0069: Warm sessions

**Status:** Accepted, 2026-12-17; steps 2 and 3 built. Step 5 of [RFC 0026](0026-the-harnesses-agents-run-in.md) (the harnesses agents run in), which decided that sessions can be kept warm. Builds on [RFC 0014](0014-conversations.md) (conversations), [RFC 0035](0035-every-run-admitted.md) and [RFC 0036](0036-limits-for-models-and-the-machine.md) (admission and limits), [RFC 0041](0041-child-runs.md) (child runs), [RFC 0050](0050-no-send-after-outside-content.md) (no send after outside content) and [RFC 0062](0062-sandboxes-on-demand.md) (sandbox hosts), and on agent-workspace's sessions.

## Summary

After a run of a conversation ends, its sandbox is kept for a few minutes of quiet. The conversation's next run, of the same agent with the same settings, starts in that sandbox: the harness is started again there with the run's prompt, as the server builds it today, and finds the files the earlier run left. An agent's setting `warm` gives the quiet minutes, `0` for none; by default a few minutes for conversations, and an agent may also keep a sandbox warm between the runs of one tree. A project limit caps how many sandboxes are warm at once, and a warm sandbox gives way to any run that needs its room. Each run stays a run of its own: its own tokens, tools, budget, time limit, ledger and audit.

## Terms

- **Warm sandbox:** a sandbox kept after its run ended, waiting for the next run of the same thread.
- **Thread:** the runs a warm sandbox may serve: one conversation (the runs of one agent with the same `thread:` label, RFC 0014), or one tree (a lead's runs and the wakes its children's answers bring, RFC 0041).
- **Turn:** one run in a session that serves several. The first run of a session is its first turn.

## What exists today

- **A sandbox lives for one run** (RFC 0026 section 5). agent-workspace makes a session from the run's manifest, starts a sandbox, prepares its workspace, fetches its inputs and skills, starts the harness with the prompt on stdin, and removes the sandbox when the harness exits.
- **Every run carries tokens of its own:** for the server's MCP door, which its tool calls go through, and for its inputs and skills. They are revoked when it ends.
- **The conversation comes from the server** (RFC 0014): a run's prompt holds the latest exchanges verbatim and a summary of earlier ones. RFC 0014 decided against keeping a harness's own session across runs: that ties memory to one harness and one sandbox, grows the cost of every run, and keeps outside text in context for good.
- **A run's own files are lost at its end** unless the agent has a named workspace, which agent-workspace holds for one session at a time.
- **On this machine** a run's sandbox was ready 0.7 to 0.9 s after it was asked for, and its harness's first model request left 0.8 to 1.6 s after ([`bench/session-start`](../../bench/session-start/README.md)). On a pool host (RFC 0062) a run can also wait for the host to start or its image to download.

## Problem

In a conversation, every message a person sends is a run, and every run pays for a new sandbox before its harness starts: the sandbox's start, its workspace prepared again (a repository cloned again), its skills fetched again, and on a fresh host the image. The person waits for all of it before the first word. What the run before made in its sandbox, a file written or a package installed, is gone, so the agent does it again or cannot go on from it.

## The design

### 1. The harness starts again; the sandbox stays

A warm sandbox keeps its files, its workspace and its installed state. The harness is started again in it for each turn, with the prompt the server builds for that run, conversation included, as for any run. The harness's own session from the turn before is not resumed.

This keeps RFC 0014's decisions whole: the server chooses what each run is given, the conversation works on any harness and model, and a turn's context is no larger for the turns before it. What a warm turn skips is the sandbox's start, the workspace's preparation and, on a pool host, finding room and the image. The harness's own start, about a second here, is paid each turn.

Every harness can resume its own saved conversation (each image's help, read 2026-12-16: Claude Code `--resume`, OpenCode `--session`, pi `--session`, Kodelet `--resume`, goose `--resume`), by a flag given when it starts, so resuming would still start the harness each turn. It is not resumed (Decided, 1).

### 2. The setting

`warm` in an agent's settings: the minutes of quiet a sandbox is kept after a run, from 0 to 30. Absent is 5. `0` keeps none.

`warm_for`: which threads `warm` applies to, `conversations`, `trees` or both. Absent is `["conversations"]`.

- **A conversation run** with `conversations` in `warm_for` leaves its sandbox warm for the same conversation.
- **A tree's run** with `trees` in `warm_for` leaves its sandbox warm for the same agent's later runs in that tree: a lead woken with each child's answer starts where its last run left off. Its children, other agents or its own copies, are threads of their own.
- **Any other run** starts in a fresh sandbox and leaves none: unrelated tasks never share a sandbox, so no task's files or context reach another's.

### 3. Which run takes a warm sandbox

A run takes a warm sandbox when all of these are true:

- the sandbox's last run was of the same agent, in the same thread;
- the agent's settings are the same version;
- the run's own tools and skills (RFC 0043) are the ones the sandbox's last run had;
- the sandbox is idle, its quiet minutes not run out, and its whole life under the cap (section 5).

Otherwise it starts a fresh sandbox, as today. A second message that arrives while its conversation's sandbox is busy starts a fresh one; when both are idle, the newer is kept and the older ended. A warm sandbox that cannot take the run (its host gone, agent-workspace refusing the turn) is ended, and the run starts a fresh one: being warm never fails a run.

Admission is unchanged (RFC 0035): a run is admitted on its lane under every limit first, then takes a warm sandbox or a fresh one.

### 4. Each turn is its own run

- **Tokens and grants.** The turn gets the run's own tokens for the MCP door, inputs and skills, and its connector grants; the turn before's were revoked when it ended, so nothing the harness kept can use them.
- **Inputs and skills** are cleared and fetched again for each turn, so a turn has only its own run's.
- **Budget and time limit** are the run's own, counted from the turn's start.
- **The ledger and audit** record each turn as the run it is. A run that took a warm sandbox says which: `warm_from`, the run whose sandbox it took.
- **Outside content carries over.** A file in the sandbox may have come from a web page an earlier turn read. A turn in a sandbox where any earlier turn read outside content is treated as having read outside content from its start (RFC 0050): it sends nothing unasked, and what it writes to memory is marked untrusted. RFC 0014 carries trust over the same way for a conversation's exchanges.

### 5. What ends a warm sandbox

- **Its quiet minutes** run out with no turn.
- **Its life:** a warm sandbox serves turns for at most 60 minutes from its first, so a busy conversation still moves to a fresh sandbox, with a fresh image, now and then.
- **A change of the agent's settings,** or the agent retired: its warm sandboxes are ended at once.
- **The kill switch** ends them all, with the runs.
- **Room.** A warm sandbox never holds back real work. A run that needs a place on a full host, the agent's named workspace, or memory under the machine's watch (RFC 0036) ends the oldest warm sandbox in its way first.
- **The project's limit** (section 6): when one more would pass it, the oldest is ended.
- **A person** ends one from the console or the API.

Each end is recorded with its reason: `quiet`, `life`, `settings`, `kill`, `room`, `limit` or `person`.

### 6. The project's limit

A project holds at most 4 warm sandboxes by default. It sets its own with `PUT /v1/warm-sandboxes/settings` and `{"max_warm": 10}`, `0` for none; the limits of RFC 0036 count runs at once, and a warm sandbox is no run. A pool host counts a warm sandbox as a place taken until a run needs it (section 5), and a host with only warm sandboxes on it counts as idle for RFC 0062's deletion, which ends them first.

### 7. The API and the console

- **Settings:** `warm` and `warm_for` on an agent, in `openapi.json` and both SDKs.
- **Runs:** `warm_from` on a run.
- **Warm sandboxes:** `GET /v1/warm-sandboxes` lists them, each with its agent, thread, last run, host, and the time it will end; `DELETE /v1/warm-sandboxes/{id}` ends one; `GET` and `PUT /v1/warm-sandboxes/settings` read and set `max_warm`. Scopes `runs:read` and `runs:write`; `max_warm` is also a section of the project's settings document (`/v1/settings`), recorded as `warm_settings.set` when changed.
- **Audit:** `sandbox.kept` (the run, until when), `sandbox.reused` (the run and `warm_from`), `sandbox.ended` (the reason).
- **The console:** the agent's settings take `warm` and `warm_for`; a run's page says when it took a warm sandbox, linking the run before; the Runs page lists the warm sandboxes, each with End.

### 8. What agent-workspace needs

agent-workspace's [RFC 0032](https://github.com/agentfellows/agent-workspace/blob/main/docs/rfcs/0032-warm-sessions.md) (warm sessions), built first. In short:

- **`warm` in a manifest:** `quiet`, how long the session stays idle, and `life`. A warm session goes `idle` when a turn completes, instead of ending, with every process the turn started stopped and its token refused until the next turn; a turn that does not complete ends it.
- **Turns:** `POST /v1/sessions/{id}/turns` with the run's manifest and prompt, under an idempotency key. The manifest may differ from the session's only in budget, time limit, inputs, skills and the tool services' headers, which carry the run's tokens. The inputs and skills are cleared and fetched again, and the harness starts again in the same sandbox. A turn's events lie between `turn.started` and `turn.ended`, which has its outcome and totals.
- **The end:** `POST /v1/sessions/{id}/end` ends an idle session; it also ends when its quiet time or life runs out, when another session needs its named workspace, or when the service stops, each recorded as `idle_ended` with its reason.

The server's client is updated through `vendor/agent-workspace`, as for any change of agent-workspace's SDK.

```mermaid
sequenceDiagram
    participant S as Server
    participant W as agent-workspace
    S->>W: create session (run 1, warm quiet 5m)
    W-->>S: run 1 ends, session idle
    Note over W: sandbox kept, files kept
    S->>W: turn (run 2: prompt, tokens, budget)
    W-->>S: run 2 ends, session idle
    Note over W: 5 quiet minutes pass
    W-->>S: session ended (quiet)
```

## Not in this RFC

- Resuming the harness's own conversation across turns (Decided, 1). If agents are seen fetching again what an earlier turn read, the server's prompt can give more of each earlier run, on every harness.
- A sandbox shared by different agents, or by unrelated tasks of one agent.
- Talk sessions with no sandbox (agent-workspace's RFC 0019), which have no sandbox to keep.
- Charging a warm sandbox's idle minutes to anyone: they hold no model spend, and are recorded on the warm sandbox only.

## What does not change

A run's prompt, conversation, memory, tools, limits, admission and audit. Briefs keep a sandbox per run unless their runs are a tree with `trees` set. An agent with `warm: 0` runs as today.

## Steps

1. **agent-workspace.** Its RFC and its build: `keep`, turns, ending an idle session, events and output by turn. Exit: a contract test in its Rust SDK in which a session with `keep` takes a second turn in the same sandbox, the second reads a file the first wrote, an idle session ends when `keep` runs out, and a turn on an ended session is refused.
2. **The server.** `warm` and `warm_for`, the match, turns in the worker, `warm_from`, outside content carried over, every end of section 5, the project's limit, the warm sandboxes API and the audit events. Exit: integration tests in which a conversation's second run takes the first's sandbox and reads its file; another conversation, a changed setting and `warm: 0` each start fresh; a turn after one that read outside content is refused a sending call; the project's limit ends the oldest; the kill switch ends them all.
3. **The console, the SDKs and the guide.** The settings, `warm_from` on a run's page, the warm sandboxes on the Runs page with End; a guide section on warm sandboxes. Exit: a person sets `warm`, sees a conversation's second run take the first's sandbox, and ends a warm sandbox from the console.

## Exit criteria

- A conversation's next run within the quiet minutes starts in the sandbox its last run left, with that run's files.
- No run takes a sandbox from another agent, another thread or other settings.
- A turn has only its own run's tokens, inputs, skills, budget and time limit, and is treated as having read outside content when any turn before it in the sandbox did.
- A warm sandbox never holds back a run that needs its place, workspace or memory.

## Decided

On 2026-12-17:

1. **The harness's own conversation is not resumed.** Each turn starts the harness with the server's prompt (RFC 0014). Resuming would give the model every earlier turn in full, but its context would grow each turn, keep outside text until the sandbox ends, overlap the server's conversation, memory and summaries, and hold only while the sandbox stays warm, so an agent would recall details in some replies and not others.
2. **The defaults:** `warm` 5 minutes, at most 30; a warm sandbox's life 60 minutes; `max_warm` 4 a project.
3. **`warm_for` absent is `["conversations"]`;** an agent adds `trees` itself.

## Implementation status

**Step 1** is agent-workspace's RFC 0032, built 2026-12-17.

**Step 2,** the server, built 2026-12-17:

- **Settings:** `warm` and `warm_for` on an agent, checked with its other settings.
- **The match** (`warm::take`): a run takes the newest idle warm sandbox of its agent, thread and settings revision whose `fit` (harness, model, profile, own tools, own skills) is its own, with at least 5 seconds of its time left. It becomes the session's next turn, with the run's id as the turn's idempotency key. A refused turn ends the sandbox as `refused` and the run starts in one of its own.
- **Threads:** a conversation is `thread:<name>`; a tree is `lane:<lane>`, the lead's lane, on which its wakes run. A tree's sandbox is kept only after a run that started children, or one that went on in its tree's sandbox.
- **Each turn its own run:** a turn's events are those after the run before it, up to its `turn.ended`; its outcome is its turn's; its output is read by turn.
- **Outside content:** `runs.warm_outside`, read by every check of the gateway beside the run's own calls.
- **Ends:** quiet, life and settings by the worker each second; the kill switch in its transaction; room on a full pool host when a run is placed, on a pool host about to be deleted, and the oldest one each second while the memory watch holds; the project's limit and a thread's older sandbox when one is kept; a person through the API. Two reasons beyond section 5's: `refused`, when agent-workspace refuses a run in it, and `failed`, when a run in it does not complete, which ends its session.
- **The API:** `GET /v1/warm-sandboxes`, `DELETE /v1/warm-sandboxes/{id}` (409 while a run is going in it), `GET` and `PUT /v1/warm-sandboxes/settings`, and the settings document's section `warm`. There is no `runs:write` scope: reading needs `runs:read`, ending one or setting the limit `runs:stop`, since either can only end warm sandboxes.
- **Tests:** `server/tests/api.rs`, against the stand-in agent-workspace, which now keeps warm sessions and their files.
  - A conversation's second run takes the first's sandbox and finds its file.
  - Another conversation, a changed setting and `warm: 0` each start fresh.
  - A person ends one.
  - A run after one that read outside content is refused a sending call.
  - The project's limit ends the oldest, and the kill switch ends them all.

**Step 3,** built 2026-12-17:

- **The console:** an agent's settings take `warm` and `warm_for` under Warm sandbox, and its page says them. A run's page links the run whose sandbox it took. The Runs page lists the warm sandboxes, with End for a person who may stop runs.
- **The SDKs:** generated from `openapi.json` with step 2, so they have every call.
- **The guide:** a page, Warm sandboxes, under Execute.
- **Not checked:** the exit criterion, a person doing this in a browser against a real agent-workspace. The console's types are checked.

