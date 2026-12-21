# A session, start to end

A session is one run of one agent, from a session file. `aw run` and `aw serve` run it the same way, in these steps:

1. **Check.** `aw` reads the session file. If the file is broken, it is turned away and nothing is created.
2. **Workspace.** `aw` prepares a fresh folder, cloned from `workspace.repository` at `workspace.commit` if given. If the session names a workspace, `aw` takes that one instead, so no other session uses it at the same time.
3. **Inputs and skills.** The files the session names are fetched, checked against their size and digest, and mounted read-only at `/inputs` and `/skills`.
4. **Sandbox.** `aw` creates a network with no route out, then the edge, then the sandbox on that network, with the workspace at `/workspace`.
5. **Setup.** The commands in `workspace.setup` run in the sandbox, before the clock starts.
6. **Start.** The clock starts and the gateway accepts calls. The harness starts, either in your terminal or headless with the prompt.
7. **Work.** Each model call is checked, priced and recorded, and network attempts and tool calls are recorded too.
8. **End.** The session ends when the harness exits, the budget runs out, the time runs out, or the session is stopped or revoked. The sandbox, the edge and the network are removed, and a named workspace is handed back.

## Outcomes

`aw` decides the outcome from the record, so it reflects what happened rather than what the agent says.

| Outcome | When | `aw run` exits with |
|---|---|---|
| `completed` | The harness finished | 0 |
| `harness_failed` | The harness exited with an error, or a headless one did nothing | 10 |
| `budget_exhausted` | The gateway turned away a call over the budget | 11 |
| `expired` | The time ran out | 12 |
| `interrupted` | You stopped `aw run` with Ctrl-C | 130 |
| `revoked` | An application ended it through `aw serve` | |
| `error` | It couldn't start | 1 |

## The record

Every step is an event in the ledger: `session.created`, `sandbox.ready`, `model.request`, `budget.consumed`, `network.blocked`, `tool.request`, `session.ended` and more. `aw events ID` prints them, and `aw serve` streams them as they are written. Nothing the agent does can write to the ledger.

When the chosen sandbox can't enforce a limit, that is written as `policy.unenforced`, so the record always says what wasn't guaranteed.

## Next steps

- Set what the agent may reach on the network with [the edge](edge.md).
- Set the session's budget and model with [the gateway](gateway.md).
