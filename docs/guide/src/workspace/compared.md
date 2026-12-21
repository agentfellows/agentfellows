# How it compares

Agent Workspace sits between the agent and the machine. It isn't an agent, and it isn't a container runtime. It uses Docker or Apple's containers to give an existing agent the limits an application needs.

| | Your key | Budget and time | Network | Record |
|---|---|---|---|---|
| **The agent on your machine** | In the agent's environment, readable by it | The agent's own settings, if any | Everything your machine reaches | The agent's own logs |
| **The agent in a plain container** | Passed into the container | None | Everything, unless you build rules | None |
| **An agent SDK** | In your process | Yours to write | Yours to write | Yours to write |
| **A hosted sandbox service** | Usually passed into the sandbox | Per service | Per service | Per service |
| **Agent Workspace** | Never in the sandbox | Enforced by the gateway on every call | Only the hosts you allow, through the edge | Every step, in one ledger |

## What sets it apart

- **Every limit is outside the agent.** The key, the budget, the clock and the network are held by `aw`, the gateway and the edge. The agent runs with full permissions inside its sandbox, and it still can't exceed them.
- **It runs the agents people already use.** Claude Code, OpenCode, pi and Kodelet each keep their own loop and tools. A session file names the harness, and `aw` sets it up.
- **One record for every agent.** Model calls, cost, tool calls, network attempts and the outcome are written the same way whatever the harness.
- **It runs on your machine.** Nothing is sent anywhere except to the model and the hosts you allow. Ollama and other local models work too.
- **A person or an application, the same session.** `aw run` opens the agent in your terminal or runs it from a prompt. `aw serve` does the same over HTTP for an application.

## When something else fits better

- To build an agent's behaviour, its prompts and its tools, an agent SDK is the right fit. Agent Workspace runs agents, and it leaves writing them to you.
- To run many sessions across machines today, a hosted service is the better choice. Agent Workspace runs sessions on one machine.

## Next steps

- Run a first session with the [Quickstart](quickstart.md).
- See how its parts fit together in [Architecture](architecture.md).
