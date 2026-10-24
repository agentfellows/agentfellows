# agentfellows-client

A Rust client for [`fella-server`](../server/)'s `/v1` API, for applications in Rust, as [`@agentfellows/sdk`](../../sdk/) is for TypeScript.

**Status:** built and tested against a running server; not published while releases are parked.

```rust
use agentfellows_client::{Client, NewRun};

let fella = Client::new("http://127.0.0.1:7080", &key);
let run = fella
    .request_run(&NewRun::new(&agent_id, "Write a post about Rust.").label("story:42"), Some("ask-42"))
    .await?;
```

- **One method an operation,** named for what it does (`request_run`, `set_member_status`, `set_budget`), each answering the API's record from [`records`](src/records.rs): `Run`, `Member`, `Agent`, `Proposal`, `Budget` and the rest, times as `chrono` times.
- **Errors:** `Error::Api` with the HTTP status, the server's `code` and its `X-Request-Id`, or `Error::Transport` when there is no answer.
- **A person's session:** `client.with_key(session)` acts as the person, for what only a person may do (giving a connector its key). Passkey ceremonies pass their options and the browser's answers through as JSON.
- **Webhook tools:** `webhook::verify(secret, header, body, now)` checks a call's `Fella-Signature` before the application acts on it.

It is written by hand, kept plain: few dependencies (`reqwest`, `serde`, `chrono`, `hmac`), no macros. Two tests keep it the same as the server: every operation in `openapi.json` is one of `OPERATIONS` or named in `NOT_HERE` with why, and every method's answer is read back from a running server. `toolsMcp` is not here: agents call their tools through agent-workspace. Build with `--features tls` for a server that is not on this machine.

```sh
cargo test -p agentfellows-client   # needs the control plane's Postgres, as its README says
```
