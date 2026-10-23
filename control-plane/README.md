# agentfellows-control-plane

The runtime of an agent system, as a Rust library an application builds on: the records and rules every system that runs AI agents for people needs, so each application does not write them again.

**Status:** its first part, the audit log, is built and tested. The rest of the runtime (what an agent may spend, its runs, approvals, a tool gateway) moves in one part at a time. The API will change before v0.1.0, and it is not published.

## The audit log

`audit` keeps a tamper-evident record of who did what: one append-only hash chain for each company the application serves. A "company" is whoever owns a chain, such as a company, a team or a project; the word is part of every hash, so it stays.

- **Every event's hash** is SHA-256 over the previous event's hash and the event's canonical encoding: a JSON object with its fields in a fixed order. Changing, removing or reordering a past event breaks every hash after it, and `audit::verify` says which event and why.
- **In your transaction:** `audit::append(&tx, company_id, entry)` records an event in the same transaction as the change it describes, so both commit or neither does. Appends for one company are serialised by a transaction-level advisory lock, `hashtext('audit:' || company_id)`.
- **As Go writes it:** the encoding is byte for byte what Go's `encoding/json` and `time.RFC3339Nano` write (`gojson`), so chains an earlier Go program wrote verify and continue. `tests/go-events.json` holds events such a program wrote.
- **Read back:** `list` pages a chain newest first; `search` narrows it by words in any field, the area of an action (the part before its dot), who acted and since when; `areas` counts the events of each area.

The application's migrations create the table. Grant the application's role only `SELECT` and `INSERT` on it, and add the trigger, so that not even the table's owner can rewrite history with ordinary statements:

```sql
CREATE TABLE audit_events (
    company_id  uuid NOT NULL,
    seq         bigint NOT NULL CHECK (seq > 0),
    occurred_at timestamptz NOT NULL,
    actor_kind  text NOT NULL,
    actor_id    text NOT NULL,
    action      text NOT NULL,
    target_kind text NOT NULL,
    target_id   text NOT NULL,
    data        text NOT NULL,  -- the exact JSON text hashed, so text and not jsonb
    prev_hash   bytea NOT NULL CHECK (length(prev_hash) = 32),
    hash        bytea NOT NULL CHECK (length(hash) = 32),
    PRIMARY KEY (company_id, seq)
);
```

`tests/schema.sql` is the table with its trigger, as the tests install it.

## Developing

```sh
docker compose up -d --wait    # Postgres for the tests, on 127.0.0.1:5439
cargo test -p agentfellows-control-plane
```

`AGENTFELLOWS_CONTROL_PLANE_TEST_DATABASE_URL` points the tests at another server.

## License

Apache 2.0. See [LICENSE](LICENSE).
