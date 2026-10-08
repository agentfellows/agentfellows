# agent-shift in Rust

The Rust version of agent-shift: a state machine on the application's Postgres ([ADR 0009](../docs/decisions/0009-a-state-machine-on-postgres.md), [RFC 0002](../docs/rfcs/0002-rust-core.md)). It lives here while the Go version at the repository root is the reference, and moves to the root when it passes everything the Go version passes.

| Crate | What it is |
|---|---|
| `agent-shift` | The library |
| `system-tests` | Not published. A worker binary the tests run as a separate process, and the tests that kill it, restart Postgres and stress it |

## Running the tests

```sh
docker compose up -d --wait        # from the repository root: Postgres on 127.0.0.1:5434
cd rust
cargo test --workspace
AGENT_SHIFT_TEST_PG_CONTAINER=agent-shift-postgres-1 cargo test --test crash postgres_restarted
```

The last test restarts the Postgres container, so run it on its own.

While working, `cargo check` is enough. Builds are capped at 4 parallel jobs in `.cargo/config.toml`, so the machine stays cool.
