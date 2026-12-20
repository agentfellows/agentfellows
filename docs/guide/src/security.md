# Keep it secure

AgentFellows is built for one organisation that runs its own server. The people in a project trust each other with its content. Agents, and anything they read, are treated as untrusted, so the protections below are built around that.

## What protects you

| Risk | Protection |
|---|---|
| A page or email tells an agent to do something | After a run reads outside content, it can send nothing without a person's approval |
| An agent does something harmful | It has only the tools you gave it. Tools can wait for approval, and budgets and rules stop a run |
| An agent looks for keys | Keys never enter its run |
| An API key leaks | It can do only what its scopes allow, and it can't approve anything |
| A person leaves | Removing them ends every way they had to sign in |
| A device is lost | Its session can't change settings, and the person can end it from another device |

## What you take care of

- **HTTPS:** the server speaks plain HTTP and answers on its own machine only. Before others use it, put a proxy with HTTPS in front.
- **The machine:** its users, disk encryption, updates and [backups](updating.md).
- **Other programs:** a program running as the same user can reach the broker, so it helps to run other software as another user.
- **Model providers:** a provider sees whatever is sent to its model.
- **Your application:** it holds an API key and shows people what they approve.

## Known limits

- The `talk` harness has no sandbox, and it runs no code.
- A search sends its words to the search service, even after a run has read outside content.
- A webhook tool counts as reading or sending only when you mark it with `outside` or `sends`.

The [threat model](https://github.com/agentfellows/agentfellows/blob/main/docs/threat-model.md) has the full list.

## Report a security issue

If you find a vulnerability, please report it privately. [SECURITY.md](https://github.com/agentfellows/agentfellows/blob/main/SECURITY.md) explains how.

## Next steps

- Put the console behind HTTPS at a lasting address, as [Choose the console's address](console-access.md#choose-the-consoles-address) explains.
- Require a person for risky actions with [approvals](approvals.md) and [guarded commands](command-rules.md).
