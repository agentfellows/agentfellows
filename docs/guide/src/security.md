# Security

AgentFellows is built for one organisation that runs its own server. People in a project trust each other with its content. Agents, and what they read, are not trusted.

## What protects you

| Risk | Protection |
|---|---|
| A page or email tells an agent to do something | After a run reads outside content, it sends nothing without a person's approval |
| An agent does something harmful | It has only the tools you gave it. Tools can wait for approval, and budgets and rules stop a run |
| An agent looks for keys | Keys never enter its run |
| An API key leaks | It does only what its scopes allow, and cannot approve anything |
| A person leaves | Removing them ends every way they had to sign in |
| A device is lost | Its session cannot change settings. The person ends it from another one |

## What you look after

- **HTTPS:** the server uses plain HTTP and answers on this machine only. Put a proxy with HTTPS in front before others use it.
- **The machine:** its users, disk encryption, updates and [backups](updating.md).
- **Other programs:** a program running as the same user can reach the broker. Run other software as another user.
- **Model providers:** a provider sees what its model is sent.
- **Your application:** it holds an API key and shows people what they approve.

## Known limits

- The `talk` harness has no sandbox. It runs no code.
- A search sends its words to the search service, even after a run reads outside content.
- A webhook tool counts as reading or sending only when you mark it with `outside` or `sends`.

The [threat model](https://github.com/kannandreams/agentfellows/blob/main/docs/threat-model.md) has the full list.

## Report a problem

Report a vulnerability privately, as [SECURITY.md](https://github.com/kannandreams/agentfellows/blob/main/SECURITY.md) describes.
