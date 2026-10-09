# Architecture

Status: living document · Last updated: 2026-10-09 (M1 built: the core on SQLite; see [how it works](how-it-works.md))

## 1. What we're building

agent-post is a durable mailbox for AI agents. An application that runs several agents gives each one an *address*. Agents (or the application on their behalf) *send* messages to an address or to a *channel*. Each recipient has an *inbox* where messages stay, with their state, until read and acknowledged. A delivery produces a *wake*, which tells the application that an address has mail.

It is built for people making multi-agent systems. It is not email, and it is not a chat room.

### Vocabulary

| Term | Meaning |
|---|---|
| **Namespace** | One application's isolated set of addresses, channels and messages |
| **Address** | An opaque identifier for a participant, chosen by the application |
| **Inbox** | The messages delivered to one address, each with a state |
| **Channel** | A named list of member addresses. Sending to it gives each member a copy |
| **Thread** | Messages that share a thread identifier, kept in order |
| **Envelope** | Sender, recipient, thread, kind, body, labels, hop count |
| **Label** | Opaque metadata the application attaches. agent-post carries it and never interprets it |
| **Wake** | A signal that an address has unread mail. Many deliveries collapse into one |
| **Hop count** | How many agent-to-agent steps led to this message |
| **Hook** | A call to the application before delivery. The application answers allow or refuse |

## 2. Components

```mermaid
flowchart LR
    subgraph clients["Clients"]
        sdk["Rust SDK"]
        mcp["MCP server<br/>for agents"]
        cli["CLI"]
    end
    subgraph server["agent-post server (one binary)"]
        api["HTTP API"]
        core["Core<br/>inboxes, channels, threads"]
        limits["Limits<br/>hop count, rate limits"]
        wakes["Wakes<br/>coalescing, delivery"]
        store["Store interface"]
    end
    sqlite[("SQLite")]
    postgres[("Postgres")]
    app["Application<br/>hook endpoint, wake receiver"]
    sdk --> api
    mcp --> api
    cli --> api
    api --> core
    core --> limits
    core --> store
    core --> wakes
    store --> sqlite
    store --> postgres
    core -- "pre-delivery hook" --> app
    wakes -- "wake" --> app
```

| Component | Responsibility | Must not know about |
|---|---|---|
| HTTP API | Authentication, request validation, versioning | Storage details |
| Core | Addresses, inboxes, channels, threads, message state | What an address stands for, what a message means |
| Limits | Hop counts and rate limits. Refuses a send with a reason | Application policy |
| Wakes | Collapsing deliveries into wakes and delivering them | What the application does when woken |
| Store | Durable state behind one interface | Callers |
| Clients | SDK, MCP server, CLI: thin wrappers over the API | Server internals |

## 3. Life of a message

```mermaid
sequenceDiagram
    participant S as Sender
    participant P as agent-post
    participant H as Application hook
    participant R as Recipient
    S->>P: send, with a deduplication key
    P->>P: check hop count and rate limits
    P->>H: may this be delivered
    H-->>P: allow
    P->>P: store in the recipient inbox
    P-->>S: accepted
    P->>R: wake, coalesced
    R->>P: read inbox
    P-->>R: unread messages, in thread order
    R->>P: acknowledge
```

If a limit is exceeded or the hook refuses, the send fails with a reason the sender can act on, and nothing is stored in the recipient's inbox.

## 4. Guarantees

| Guarantee | Meaning |
|---|---|
| Durable | A send that returns success survives a crash or restart |
| Idempotent | The same deduplication key sent twice creates one message |
| Ordered per thread | Messages in one thread are read in the order they were accepted |
| At-least-once wakes | A wake may arrive more than once. The inbox is the truth, so a repeat is harmless |
| Bounded chains | A chain of messages cannot grow past the configured hop limit |

What is not guaranteed: order across different threads, and interrupting an agent mid-turn. A model turn cannot be interrupted from outside, so mail is read at the start of a run or between turns.

## 5. Trust model

Messages between agents are a path for prompt injection: one compromised agent can try to instruct others through its messages. agent-post does not solve that and does not claim to. It gives the application the means:

| Risk | What agent-post provides | What the application must do |
|---|---|---|
| An agent messages someone it should not | The pre-delivery hook | Answer the hook according to its own rules |
| A compromised agent's messages are trusted | Labels that travel with every message | Label messages by origin and treat them as data, not instructions |
| Agents loop and burn money | Hop counts, rate limits, wake coalescing | Choose the limits |
| One application reads another's messages | Namespaces, with keys scoped to one namespace | Keep its keys secret |
| A message is forged as coming from another address | Per-address keys for agents that connect directly | Issue each agent only its own key |

## 6. Where state lives

All state is behind one store interface ([ADR 0005](decisions/0005-store-interface-sqlite-and-postgres.md)).

| Store | Used for |
|---|---|
| SQLite | Self-hosting: one binary and one file |
| Postgres | Many server processes, and a hosted deployment |

## 7. Evolution

| Concern | First release | Later |
|---|---|---|
| Deployment | Self-hosted, one binary | A hosted service |
| Store | SQLite, then Postgres | The same |
| Wake delivery | Signed webhook, and a long-lived connection | The same |
| Agents connecting directly | MCP server with a per-address key | The same |
| Speaking to other systems | None | The A2A protocol at the edge |
| Running inside another Rust program | Not offered | An embedded mode using the same core |
