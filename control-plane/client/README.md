# agentfellows-client

A Rust client for [`fella-server`](../server/)'s `/v1` API, for applications in Rust, as [`@agentfellows/sdk`](../../sdk/) is for TypeScript.

**Status:** built and tested against a running server; not published while releases are parked.

```rust
use agentfellows_client::{Client, MemberStatus, NewRun, Outcome};

let fella = Client::new("http://127.0.0.1:7080", &key)?;
let run = fella
    .with_idempotency_key("story-42-run-1")
    .request_run(&NewRun::new(&agent_id, "Write a post about Rust.").label("story:42"))
    .await?;
if run.outcome == Some(Outcome::Blocked) {
    println!("held: {}", run.reason);
}
fella.set_member_status(&agent_id, MemberStatus::Paused, "a review first").await?;
```

- **One method per operation,** named for what it does (`request_run`, `set_member_status`, `set_budget`). Each method returns the API's record from [`records`](src/records.rs): `Run`, `Member`, `Agent`, `Approval`, `Budget` and the rest, with times as `chrono` times.
- **Typed words:** wherever the API allows only a few fixed words, the client has an enum (`MemberStatus`, `RunStatus`, `Outcome`, `ToolKind`, `HoldKind`, `ApprovalStatus`, `Decision`, `Period`, and `Scope::Label("story:42")`). Each has an `Unknown` case, so a new word from a newer server keeps working with an older client.
- **Builders:** `NewMember::agent("Ada").in_group(&id)`, `Tool::webhook(name, url).needs_approval(24)`, `Tool::connector("web.search")`, `NewHold::stop_all(reason)`, `NewRun::new(agent, task).label("story:42")`.
- **Retries:** `with_idempotency_key(key)` sends the key with the next create requests, and the server carries each one out once, however often it is sent.
- **Time limits:** every request has 30 seconds to finish (`TIMEOUT`). To use your own settings, pass a `reqwest::Client` to `Client::with_http`.
- **Errors:** `Error::Api` carries the HTTP status, the server's `code` and its `X-Request-Id`. `Error::Transport` means no answer came back.
- **A person's session:** `client.with_key(session)` acts as the person, for the few things only a person can do (such as giving a connector its key). Passkey ceremonies pass their options and the browser's answers through as JSON.
- **Webhook tools:** `webhook::verify(secret, header, body, now)` checks a call's `Fella-Signature`, so the application can trust a call before it acts on it.

The client is written by hand so that it reads well in use. It has few dependencies (`reqwest`, `serde`, `chrono`, `hmac`) and one small macro, `words!`, that writes the enums. The examples in the docs are compiled as tests. Two more tests keep the client in step with the server: every operation in `openapi.json` is either one of `OPERATIONS` or named in `NOT_HERE` with the reason, and every method's answer is read back from a running server. `toolsMcp` isn't included, because agents call their tools through agent-workspace. For a server that is on another machine, build with `--features tls`.

```sh
cargo test -p agentfellows-client   # needs the control plane's Postgres, as its README says
```
