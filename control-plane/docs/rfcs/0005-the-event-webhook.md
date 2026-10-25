# RFC 0005: The event webhook

**Status:** Accepted, 2026-10-25, by the maintainer; built on 2026-10-25.

## Summary

An application learns what changed on the server's side, such as a run ending, a proposal decided or a budget spent, from an event webhook: the project's audit chain, posted to an address the application sets, as it grows. An application that keeps its own copy of the server's records, for its pages and queries, keeps it up to date from these events, and can always build it again from `/v1`.

## Why the audit chain

Every change the server makes is already an event in the project's audit chain, written in the change's own transaction, one at a time per project, each with a `seq` one higher than the last. Delivering that chain needs nothing new written per change, and it gives the guarantees a receiver needs:

- **Nothing is missed:** an event exists if and only if its change committed, and the endpoint keeps the last `seq` delivered.
- **Nothing comes out of order:** batches go oldest first, and the next batch starts after the last one taken.
- **A receiver that was down catches up:** delivery starts again where it stopped, or from the first event with `start: beginning`.

An event says what changed, not the whole record: `run.done` names the run, and the application reads it with `GET /v1/runs/{id}` when it needs more.

## Design

```mermaid
sequenceDiagram
    participant S as fella-server
    participant DB as audit chain
    participant A as the application
    S->>DB: a run ends: run.done, seq 812, in the run's transaction
    loop the worker, every second
        S->>DB: events after delivered_seq, at most 100
        S->>A: POST url {"events": [...]}, Fella-Signature
        A-->>S: 2xx
        S->>DB: delivered_seq = 812
    end
```

- **One endpoint a project:** `PUT /v1/event-endpoint` with `url`, `actions` (prefixes such as `run.`; none for every one) and `start` (`now` or `beginning`); `GET` and `DELETE`. Scopes `events:read` and `events:write`. The project needs a webhook secret, which signs every batch as it signs webhook tools' calls.
- **Delivery:** the worker leases each due endpoint, so two servers never send the same batch, reads up to 100 events after `delivered_seq`, posts those whose action starts with one of the prefixes, and moves `delivered_seq` past the whole batch when it is taken with a 2xx. Events the prefixes pass over move it too, without a post.
- **Refusals:** anything but a 2xx, or no answer within 10 seconds, is kept on the endpoint (`failures`, `last_error`) and sent again after 2, 4, 8 seconds and so on, at most an hour apart. A batch may therefore arrive twice; a receiver keeps the highest `seq` it has taken and ignores what is not above it.
- **Delivering writes nothing into the chain,** or every delivery would make an event to deliver.

## Not in this RFC

- More than one endpoint a project, and per-endpoint secrets.
- Giving up on an endpoint that refuses for days: it keeps waiting an hour between tries, and `GET /v1/event-endpoint` shows why.
