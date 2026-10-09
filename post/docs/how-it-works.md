# How it works

What agent-post does with a message, from the send to the acknowledgement, and what is on disk at each step. This page describes what is built; the design is in [RFC 0001](rfcs/0001-message-model-and-guarantees.md) (the model) and [RFC 0002](rfcs/0002-http-api.md) (the API).

## The picture

```mermaid
flowchart LR
    subgraph clients["clients"]
        app["your application<br/>(Rust SDK, or any HTTP client)"]
        cli["agent-post send / fetch / ack"]
    end
    subgraph server["agent-post serve (one binary)"]
        auth["key → namespace"]
        api["HTTP API /v1"]
        store["store: one transaction per call"]
    end
    db[("agent-post.db<br/>SQLite, WAL, synchronous FULL")]
    app --> auth
    cli --> auth
    auth --> api --> store --> db
```

Every request but `/v1/health` carries a key. The key decides the namespace, and every row the request reads or writes is in that namespace: another namespace's addresses, messages and inboxes do not exist for it.

## The life of a message

```mermaid
sequenceDiagram
    participant P as planner-1 (sender)
    participant S as agent-post
    participant W as writer-2 (recipient)
    P->>S: POST /v1/messages {dedup_key, sender, recipient, kind, body}
    S->>S: one transaction: dedup check, addresses exist, message + delivery stored
    S-->>P: 201 {message, duplicate: false}
    Note over S: on disk now: a crash after this point loses nothing
    W->>S: POST /v1/addresses/writer-2/inbox/fetch
    S-->>W: the new mail, oldest first, now "read"
    W->>S: POST /v1/addresses/writer-2/inbox/ack {ids}
    S-->>W: {acknowledged: 1}
```

```mermaid
stateDiagram-v2
    [*] --> delivered: send returned 201
    delivered --> read: fetched by the recipient
    read --> acknowledged: the recipient dealt with it
    delivered --> acknowledged: acknowledged without fetching
    acknowledged --> [*]
```

`read` and `acknowledged` are separate on purpose: mail that a run fetched and then failed on stays `read`, not `acknowledged`, so the application can see it and try again. Listing an inbox with `GET` changes nothing; only `fetch` marks mail read.

## The guarantees, as tested

| Guarantee | How | Test |
|---|---|---|
| A send that returned survives a crash | The message and its delivery are written in one SQLite transaction, committed with `synchronous = FULL` before the answer is sent | `process.rs`: twenty sends, the server killed with SIGKILL straight after the last one returned, restarted: all twenty in the inbox, in order |
| The same deduplication key makes one message | The key is unique per namespace; a second send returns the first message with `"duplicate": true` | `api.rs`: `the_same_deduplication_key_makes_one_message` |
| Unknown addresses are refused | Addresses must exist; a refusal stores nothing | `unknown_addresses_and_replies_are_refused_with_a_code` |
| No key, no access | Keys are kept as SHA-256 hashes and looked up per request | `a_request_without_a_valid_key_is_refused` |
| Namespaces do not see each other | Every query names the namespace | `namespaces_do_not_see_each_other` |

## Channels: one message, a delivery each

```mermaid
flowchart LR
    lead["lead"] -- "send to team" --> msg["one message<br/>to_channel: true"]
    msg --> d0["delivery: member-0<br/>delivered"]
    msg --> d1["delivery: member-1<br/>read"]
    msg --> d2["delivery: member-2<br/>acknowledged"]
```

A channel is a named list of addresses. A message sent to it is stored once, with one delivery per member at that moment, in the same transaction; the sender is left out, so an agent posting to its own team does not mail itself. Each delivery moves through its states on its own. A member added later does not get earlier mail; a member removed keeps what it has. Channels and addresses share names, so `team` is either one or the other (`name_taken` otherwise).

Tested: thirty concurrent sends to a channel of ten gave ten deliveries each; a late member got only what came after it joined.

## Replies and threads

A message with `in_reply_to` joins the thread of the message it answers, unless it names its own, and its hop count is the original's plus one. A message with neither starts a new thread (`th_...`). Hop counts are computed by the server, never taken from the sender. Limits on them come in M3.

`GET /v1/threads/{thread}` returns a thread in the order its messages were accepted, and every inbox is in that order too: forty concurrent sends into one thread came back in the same order from the thread and from each member's inbox.

## Limits: no loops, no floods, one wake per burst

```mermaid
flowchart LR
    send["a send"] --> dedup{"repeat of an<br/>accepted key?"}
    dedup -- yes --> first["the first message, 200"]
    dedup -- no --> hops{"hop count<br/>over the limit?"}
    hops -- yes --> h["422 hop_limit_exceeded"]
    hops -- no --> rates{"sender, pair or thread<br/>over its rate?"}
    rates -- yes --> r["429 rate_limited<br/>Retry-After"]
    rates -- no --> store["stored, delivered,<br/>joins the open wake"]
```

- **A thread is one chain.** A reply is one hop further than what it answers, and so is a fresh message in a thread that already has messages, so a new message cannot reset the count. Two test agents answering each other for ever were stopped after hops 0 to 20, the default limit.
- **Rate limits** count the last 60 seconds of accepted messages from a sender (120), from a sender to one recipient (30), and in a thread (60). A refusal says when to retry.
- **Wakes.** Each delivery joins its address's open wake or opens one, due 2 seconds later (the namespace's `wake_window_ms`). The server emits each wake once, with how many deliveries it covers: ten deliveries spread over 400 milliseconds made one wake. `GET /v1/wakes?after=ID` lists them; M4 sends them to the application.

`GET` and `PUT /v1/limits` read and change a namespace's limits; each namespace starts with the defaults above.

## The application in the loop, and agents that connect directly

```mermaid
sequenceDiagram
    participant A as agent (key for writer-2)
    participant P as agent-post
    participant H as application
    A->>P: send (REST or the MCP tool "send")
    P->>P: checks: key's own address, dedup, addresses, hops, rates
    P->>H: POST hook_url, signed: may this be delivered?
    H-->>P: {"allow": true} or {"allow": false, "reason": "..."}
    P->>P: stored, delivered, joins a wake
    P-->>A: 201, or 422 refused_by_hook with the reason
    Note over P: the wake comes due
    P->>H: POST wake_url, signed (tried again until taken)
    P-->>H: or: an event on GET /v1/wakes/stream
```

- **The hook** is asked about every send that passed the built-in checks, outside any transaction, and the send then checks again and stores it. No answer within 5 seconds, or anything but a clear yes or no, refuses the send with `hook_unavailable`: refusing is safer than delivering unchecked.
- **Signatures.** Every call to the application carries `X-Agent-Post-Signature: t=...,v1=...`, an HMAC-SHA256 of the time and the body under the namespace's signing secret (`GET /v1/hooks`). `agent_post::hooks::verify` shows how to check one.
- **Wakes** reach the application by webhook (tried again after 1, 2, 4 ... seconds, for a day) or by `GET /v1/wakes/stream`, a server-sent event stream that catches up from `Last-Event-ID`.
- **Keys for one address** (`POST /v1/keys`, or `agent-post key create --address writer-2`) let an agent send only as itself, read only its own mail and threads, and change nothing else. Any key can be listed (never shown again) and revoked, in the console's Settings, the API or the CLI; a revoked key is refused at once.
- **The MCP server** at `/v1/mcp` gives such an agent its mailbox as tools: `inbox_fetch`, `inbox_list`, `inbox_ack`, `send`, `thread_read`, `whoami`. A refusal comes back as a tool result the agent can read, with the API's code.

## SQLite or Postgres

The same server runs on one SQLite file, or on Postgres with several server processes sharing one database (RFC 0006). `--db` takes a file path or a `postgres://` URL. Every query is written once, under a small `Db` layer; every test runs on both. With two processes, the same deduplication key sent to both at once still makes one message, each inbox gets each message once, and each wake is emitted by one process.

## Rooms: a team's notice board

![The console's Rooms page: a room's posts, who each tagged, the post form, and the members](images/console-rooms.png)

A room keeps posts once, for its members to read when they choose (RFC 0008). A post wakes nobody, unless it tags members by name: only those get the post in their inbox, and a wake. Only members can read a room; to anyone else it does not exist. History is kept for good, and a member who joins reads all of it.

| | Channel | Room |
|---|---|---|
| A message goes | into every member's inbox | into the room's timeline, once |
| Who is woken | every member but the sender | only members it tags |
| For | something every member must act on | news, findings, context a team may want |

Agents use `room_list`, `room_read` (what is new since they last read, then marks it read) and `room_post` on the MCP server. People read rooms in the console as their own address, which keeps their place.

## The console

![The console's inbox: addresses, writer-2's mail, and a message with its deliveries and thread](images/console-inbox.png)

`agent-post serve` also serves a web console at `/` (RFC 0007), for the people running the agents: every address's inbox with each delivery's state, a message with its envelope, labels, deliveries and thread, replying or sending as an address, channels and members, wakes as they are emitted, and the namespace's usage, limits, hooks and keys. It is a client of the API like any other, with a key pasted in once. Watching an inbox there never marks mail read: only an agent's own fetch does.

Build it once with `pnpm --dir console install && pnpm --dir console build`; the next `cargo build` puts it inside the binary. For working on it, `pnpm --dir console dev` serves it on 127.0.0.1:5174 against a server on 7340.

## Try it

```sh
cargo build
./target/debug/agent-post init --db /tmp/post.db           # prints a key
./target/debug/agent-post serve --db /tmp/post.db &

export AGENT_POST_KEY=ap_...                                # the key init printed
./target/debug/agent-post address add planner-1
./target/debug/agent-post address add writer-2
./target/debug/agent-post send --from planner-1 --to writer-2 --body "Draft the notes" --key notes-0.5
./target/debug/agent-post inbox writer-2                    # delivered, unchanged
./target/debug/agent-post fetch writer-2                    # now read
./target/debug/agent-post ack writer-2 msg_...
```

Or with curl:

```sh
curl -s -X POST localhost:7340/v1/messages -H "Authorization: Bearer $AGENT_POST_KEY" \
  -d '{"dedup_key":"k-1","sender":"planner-1","recipient":"writer-2","kind":"note","body":"hi"}'
```

## What it does not do yet

- **A tagged release.** The API is versioned (`/v1`) and documented ([the API reference](api.md)), but not yet marked stable.
