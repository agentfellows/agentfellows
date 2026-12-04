# Threat model

What AgentFellows protects, from whom, how, and what it leaves to you. To report a way around a protection, see [SECURITY.md](../SECURITY.md).

It is built for **one organisation running its own server**. The people in a project trust each other with its content. The agents are not trusted, and neither is anything they read.

## What is protected

1. **Keys** to model providers and outside services.
2. **What agents do in your name:** sending, publishing, paying, deleting.
3. **The project's content:** files, memory, conversations.
4. **The record** of who did and decided what.

## The parts and who trusts whom

```mermaid
flowchart LR
    P[Person with a passkey] --> A[Your application]
    A -->|API key or session| S[fella-server]
    S --> D[(Postgres)]
    S -->|Unix socket| B[fella-broker]
    B -->|keys| O[Outside services]
    S --> W[agent-workspace]
    W --> X[Agent, in a sandbox]
    X -->|run's token| S
```

- **fella-server** decides what each caller may do and keeps the record. It holds no key to an outside service.
- **fella-broker** is the only program that reads those keys. It does one action at a time, on a grant that lasts at most an hour and ends with its run.
- **agent-workspace** runs the agents. A system made by `fella init` gives it no way into the database.
- **An agent** reaches the server's tools with a token that works only while its run does.

## Threats and protections

| Threat | Protection |
|---|---|
| **A page, email or file tells an agent to do something** | A run that read outside content sends nothing without a person's approval. The mark follows the text to other agents, through child runs, briefs and rooms |
| **An agent does something harmful by itself** | It has only the tools it was given. Tools can wait for a person's approval, and budgets and circuit breakers stop a run |
| **An agent tries to get at keys or the machine** | Keys never enter its run. In a Docker sandbox the only way out is a gateway that refuses every address not allowed, and private ones |
| **An API key leaks** | It carries only the scopes it was given. It approves nothing, reads no connector's key, and invites no one once a person has a passkey |
| **A person's session is stolen** | Adding a way in, or removing a person, needs a sign-in from the last 10 minutes. Tools set to need a passkey are approved only with one |
| **A device is lost** | Its session reads and works with the agents, but changes no settings and adds no one. The person ends it from another session |
| **A person leaves** | Removing them ends their sessions, passkeys, recovery codes and invite at once |
| **A project points the server at your network** | Private addresses are refused unless you list them |
| **The database is copied** | API keys, sessions, invites and run tokens are kept only as hashes, and connectors' keys are not in it. The webhook secret is, and so is all content |

## Known limits

- **A search carries its words out.** A run that read outside content may still search, and the search service sees what it searches for. It opens only web addresses it was given, and any other waits for a person.
- **Flags are only as good as who sets them.** A webhook tool counts as reading outside content or as sending only when it is marked so. A key with `agents:write` sets those marks and whether a tool needs approval: give that scope sparingly. An MCP server's own word decides whether a tool of its only reads.
- **The knowledge store trusts its files.** One whose header does not say it came from outside is taken as the project's own.
- **The `talk` harness has no sandbox.** It runs no code, only a conversation with the server's tools.
- **Programs of the same user are trusted.** Any program running as the broker's user can open its socket or read a file store of keys. Run other software as another user.
- **The record can be rewritten by the database's owner.** Each event is chained to the one before, so a partial change shows; a whole new chain does not. Keep a copy elsewhere if you need proof.
- **`git` connects by itself.** A plugin's repository address is checked first, but a redirect after that is not.
- **Many callers at once.** One caller may ask 300 times a second, and no more. The server does not hold back many at once, or a slow connection: a proxy in front can. A plugin's repository has no size limit: git gives up only on a stalled download.
- **A passkey signs a challenge, not the words on the screen.** A compromised application could show one thing and have another approved.

## What is left to you

- **TLS.** The server speaks plain HTTP on this machine only, unless told otherwise. Put a proxy with TLS in front before anyone else reaches it, and keep the addresses under `/v1/hooks/` out of its logs, as the server does: they hold secrets.
- **The machine:** its users, disk encryption, updates and backups. Backups hold the project's content.
- **The models.** A provider sees what its model is sent.
- **Your application.** It holds an API key and people's sessions, and shows people what they approve.
