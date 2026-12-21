# Architecture

`aw` is one program on your machine. For each session it starts two containers, a sandbox and an edge, on a network of their own. The gateway, the part that holds your key, runs inside `aw`, outside both containers.

```text
 you or your application
        │ session file + prompt
        ▼
 ┌───────────────── aw, on your machine ─────────────────┐
 │ session manager  starts and ends the session          │
 │ gateway          holds the key, meters, budget, clock ├──► model
 │ ledger           every step of every session          │
 └──────┬──────────────────────────────────────▲─────────┘
        │ starts                               │ model and tool calls,
        ▼                                      │ with the edge secret
 ┌──────────── session network: no route out ──┼─────────┐
 │ ┌─────────────────┐   all traffic   ┌───────┴───────┐ │
 │ │ sandbox         ├────────────────►│ edge          ├─┼──► allowed
 │ │ the agent       │  :8080 model    │ model door    │ │    hosts
 │ │ /workspace      │  :3128 proxy    │ allow list    │ │
 │ │ session token   │                 │ edge secret   │ │
 │ └─────────────────┘                 └───────────────┘ │
 └───────────────────────────────────────────────────────┘
```

## The parts

| Part | Where it runs | What it does |
|---|---|---|
| **Session manager** | In `aw` | Reads the session file, prepares the workspace, starts the containers and the harness, ends the session, and decides its outcome. |
| **Gateway** | In `aw` | Checks each call's session token and edge secret, adds your key, prices each reply, and turns away calls that are over the budget or past the clock. |
| **Sandbox** | A container | The agent and its workspace, mounted at `/workspace`. Its network reaches the edge only. |
| **Edge** | A container | The sandbox's only way out. It forwards model and tool calls to the gateway, and other connections to allowed hosts. |
| **Ledger** | In `aw` | Records every event. Only `aw`, the gateway and the edge write to it, and the agent can't. |
| **Workspace store** | Your disk | Named workspaces, kept between sessions and used by one session at a time. |
| **Service API** | In `aw` | `aw serve` offers the same sessions over HTTP, for applications. |

## Who holds what

| | Session token | Edge secret | Your model key |
|---|---|---|---|
| Sandbox | Yes | No | No |
| Edge | Passes it on | Yes | No |
| Gateway | Checks it | Checks it | Yes |

The gateway needs both the token and the secret. A token copied out of the sandbox is of no use without this session's edge, and both end with the session.

## Where things are kept

```text
~/.agent-workspace/            $AW_HOME
├── aw.db                      the ledger: every event of every session
├── prices.toml                your own model prices, if any
├── workspaces/NAME/           workspaces kept between sessions
└── sessions/ID/
    ├── workspace/             the agent's working copy, mounted at /workspace
    └── harness.out            a headless session's output
```

## Built in Go

`aw` is written in Go, with one package per part. Each part knows only what it needs to: the gateway knows nothing of sandboxes, and the sandbox knows nothing of models.

## Next steps

- Follow what an agent can reach in [How the agent communicates](communication.md).
- Follow one session from start to end in [A session, start to end](sessions.md).
