# Security

Agent Workspace assumes the agent might be hostile: prompt-injected, misconfigured, or driven by someone trying to exceed its limits. For that reason, every limit is enforced outside the agent.

## What is protected, and how

| What | How |
|---|---|
| Your model key | Only in the gateway. The sandbox holds a session token that works only through this session's edge, and only until the session ends |
| Spend | Every reply is priced. Calls over the budget are turned away |
| Time | Calls after the clock runs out are turned away, and the sandbox is removed |
| Your files | The sandbox sees only its workspace, and read-only inputs and skills |
| The network | The sandbox's only way out is the edge, to the hosts allowed |
| The model | With `agent.model` set, the gateway turns away any other model |
| The record | Written only by `aw`, the gateway and the edge |

## Known limits

It helps to know where the protection ends:

- **A container shares the host's kernel.** A flaw in the kernel or in Docker could let an agent out. Apple's containers give each session its own kernel.
- **`--sandbox=none` isolates nothing.** It runs the agent on your machine, which suits trying things out.
- **An allowed host is allowed for everything.** The edge can't see inside HTTPS.
- **A budget can be passed by one reply,** for calls already running when it is reached.
- **On Linux, `aw` works best as an ordinary user.** As root, the sandbox can't write to its workspace.

When a sandbox can't enforce a limit, that is recorded as `policy.unenforced`.

## Report a vulnerability

If you find a security issue, please report it privately. The repository's [SECURITY.md](https://github.com/agentfellows/agent-workspace/blob/main/SECURITY.md) explains how.

## Next steps

- See every command and setting in [aw commands](commands.md).
- Read the design behind each part in [Design records](records.md).
