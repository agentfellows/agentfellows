# A session, start to end

A session is one run of one agent, from a session file. `aw run` and `aw serve` run it the same way.

1. **Check.** `aw` reads the session file. A broken one is refused, and nothing is created.
2. **Workspace.** A fresh folder, cloned from `workspace.repository` at `workspace.commit` if given, or the named workspace, taken so no other session uses it at the same time.
3. **Inputs and skills.** Files the session names are fetched, checked against their size and digest, and mounted read-only at `/inputs` and `/skills`.
4. **Sandbox.** A network with no route out, then the edge, then the sandbox on that network, with the workspace at `/workspace`.
5. **Setup.** The commands in `workspace.setup` run in the sandbox, before the clock starts.
6. **Start.** The clock starts and the gateway accepts calls. The harness starts, in your terminal or headless with the prompt.
7. **Work.** Each model call is checked, priced and recorded. Network attempts and tool calls are recorded.
8. **End.** The harness exits, the budget runs out, the time runs out, or the session is stopped or revoked. The sandbox, the edge and the network are removed, and a named workspace is handed back.

## Outcomes

`aw` decides the outcome from the record, not from what the agent says.

| Outcome | When | `aw run` exits with |
|---|---|---|
| `completed` | The harness finished | 0 |
| `harness_failed` | The harness exited with an error, or a headless one did nothing | 10 |
| `budget_exhausted` | The gateway refused a call over the budget | 11 |
| `expired` | The time ran out | 12 |
| `interrupted` | You stopped `aw run` with Ctrl-C | 130 |
| `revoked` | An application ended it through `aw serve` | |
| `error` | It could not start | 1 |

## The record

Every step is an event in the ledger: `session.created`, `sandbox.ready`, `model.request`, `budget.consumed`, `network.blocked`, `tool.request`, `session.ended` and more. `aw events ID` prints them, and `aw serve` streams them as they are written. Nothing the agent does can write to it.

A limit the chosen sandbox cannot enforce is written as `policy.unenforced`, so the record always says what was not guaranteed.
