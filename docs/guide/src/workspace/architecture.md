# Architecture

`aw` is one program on your machine. For each session it starts two containers, a sandbox and an edge, on a network of their own. The gateway, the part that holds your key, runs inside `aw`, outside both.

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
| **Session manager** | In `aw` | Reads the session file, prepares the workspace, starts the containers and the harness, ends the session and decides its outcome. |
| **Gateway** | In `aw` | Checks each call's session token and edge secret, adds your key, prices each reply, and refuses calls over the budget or after the clock. |
| **Sandbox** | A container | The agent and its workspace, mounted at `/workspace`. Its network reaches the edge and nothing else. |
| **Edge** | A container | The sandbox's only way out. It forwards model and tool calls to the gateway, and other connections to allowed hosts. |
| **Ledger** | In `aw` | Records every event, written only by `aw`, the gateway and the edge, never by the agent. |
| **Workspace store** | Your disk | Workspaces with a name, kept between sessions, one session at a time. |
| **Service API** | In `aw` | `aw serve`: the same sessions over HTTP, for applications. |

## Who holds what

| | Session token | Edge secret | Your model key |
|---|---|---|---|
| Sandbox | Yes | No | No |
| Edge | Passes it on | Yes | No |
| Gateway | Checks it | Checks it | Yes |

The gateway needs both the token and the secret. A token copied out of the sandbox is useless without this session's edge, and both end with the session.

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

`aw` is written in Go, one package per part, and each part knows only what it must: the gateway knows nothing of sandboxes, and the sandbox nothing of models. New components are written in Rust, and Go parts are replaced one at a time ([ADR 0013](https://github.com/kannandreams/agent-workspace/blob/main/docs/decisions/0013-rust-for-new-components.md)).
