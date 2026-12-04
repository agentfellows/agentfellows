# RFC 0015: Runs as AG-UI events

**Status:** Accepted, 2026-11-03, steps 1 and 2 built.

## Summary

An application that shows an agent at work needs the run as it happens: its tool calls with what they were asked and answered, its text, what waits for a person, and how it ended. AG-UI is an open protocol of such events, which clients such as CopilotKit already draw. This server answers a run in AG-UI's shapes, built from what it holds itself: the run's lifecycle, the gateway's record of each tool call, the harness's output and the proposals. Nothing comes from the agent's own account of what it did.

## The design

1. **`GET /v1/runs/{id}/ag-ui`** answers the run's events so far, each under a key that never changes, and whether the run has ended; asked with how many the client knows, it waits for more, as the notices' feed does. A server-sent stream of the same events may follow; the events would not change.
2. **Lifecycle:** `RUN_STARTED`, with the run's thread as AG-UI's thread; at the end `RUN_FINISHED`, or `RUN_ERROR` saying why, after a `CUSTOM` event with the run's cost.
3. **Tool calls** from the gateway: `TOOL_CALL_START`, `TOOL_CALL_ARGS` with the arguments as JSON text, `TOOL_CALL_END`, and `TOOL_CALL_RESULT` once answered, cut at 4,000 characters, or saying the call was refused. A result is outside content when its tool is.
4. **Text** from the harness's output: one `TEXT_MESSAGE_START`, `TEXT_MESSAGE_CONTENT` and `TEXT_MESSAGE_END` for each text it wrote, as whole as the harness writes them (OpenCode a part at a time).
5. **Proposals** as a `CUSTOM` event named `proposal` for each change of status. Step 2 makes a waiting one AG-UI's interrupt.
6. **Not taken from clients:** tools, state or history a client sends. A run's tools are the catalog's and its conversation the server's (RFC 0014).

## Steps

1. The events, as above. Exit: a client draws a run's calls, text and end from them alone.
2. Interrupts: a proposal waiting for a person as `RUN_FINISHED` with an interrupt outcome, deciding it resuming the work.
3. A run started by AG-UI's `RunAgentInput`: a thread and a message, nothing else from the client.

## As built

Step 2, on 2026-12-03. A run that ends done with proposals still waiting finishes with `RUN_FINISHED`'s `outcome` `{"type": "interrupt", "interrupts": [...]}`, one for each: the proposal's id, the reason `tool_call` with the call's id, a message and when it expires. Decided in building:

- **The event never changes.** What counts is whether the proposal waited when the run ended, so `RUN_FINISHED` reads the same once it is decided. AG-UI marks `outcome` as a draft.
- **Deciding wakes the agent in the same thread,** once for each proposal, with what was decided, as a child's end wakes its parent's agent: on the run's lane, the same kind of work, through the shift hook when there is one. An approved proposal wakes it once its action is done.
- **Only a run with a `thread:` label is resumed.** Another has no conversation to go on with; it is still shown as interrupted. A proposal decided while its run was going, or one that expired, wakes no one.
- **No outside content in the task.** The agent is not told an outside tool's result or failure, nor arguments marked untrusted.
- **A person decides through the proposal's own routes,** not AG-UI's `resume`, which belongs to step 3.
