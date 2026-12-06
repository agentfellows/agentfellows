# Security

Agent Workspace assumes the agent is hostile: prompt-injected, misconfigured, or driven by someone trying to exceed its limits. So every limit is enforced outside it.

## What is protected, and how

| What | How |
|---|---|
| Your model key | Only in the gateway. The sandbox holds a session token that works only through this session's edge, and only until the session ends |
| Spend | Every reply is priced. Calls over the budget are refused |
| Time | Calls after the clock are refused, and the sandbox is removed |
| Your files | The sandbox sees only its workspace, and read-only inputs and skills |
| The network | The sandbox's only way out is the edge, to the hosts allowed |
| The model | With `agent.model` set, the gateway refuses any other |
| The record | Written only by `aw`, the gateway and the edge |

## Its limits

- **A container shares the host's kernel.** A flaw in the kernel or in Docker could let an agent out. Apple's containers give each session its own kernel.
- **`--sandbox=none` isolates nothing.** It runs the agent on your machine, for trying things out.
- **An allowed host is allowed for everything.** The edge cannot see inside HTTPS.
- **A budget can be passed by one reply,** for calls already running when it is reached.
- **On Linux, run `aw` as an ordinary user.** As root, the sandbox cannot write to its workspace.

A limit a sandbox cannot enforce is recorded as `policy.unenforced`.

## Reporting a vulnerability

Report it privately, as the repository's [SECURITY.md](https://github.com/agentfellows/agent-workspace/blob/main/SECURITY.md) says.
