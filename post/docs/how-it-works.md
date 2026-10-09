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

- **Limits** (hop limit, rate limits, wake coalescing) in M3, **the hook, wakes and the MCP server** in M4, **Postgres** in M5.
- **Wakes:** nothing tells an application that mail arrived yet. Until M4, the recipient's run fetches at its start.
- **Keys per address:** a namespace key can send as any address in the namespace (RFC 0001). Keys for one address come in M4.
