# agent-coffer

Credentials for AI agents that never have to hold them.

**How it works:** a secret stays in a store. An agent's run gets a short grant to use it through one tool, and the tool, outside the agent, redeems the grant at the moment it acts. Every use is counted, and every grant can be revoked. That way an agent can send the email or call the API it needs, and the key itself stays out of its reach.

```text
 agent (sandbox)          your tool code (outside)                 agent-coffer
 ───────────────          ────────────────────────                 ────────────
 "reply to ticket 812" ──► send_email(run-7, ...) ──redeem(run-7, send_email, support_mailbox)──► live grant?
                                                   ◄──────────── the secret, in memory only ──────  count the use
                          signs the request, sends it                                             read the store
 ◄── "sent" ───────────── returns the result, never the secret
```

It is a Rust library. It runs inside your program, on your Postgres database, with no extra server.

> **Status:** early, and the API will keep changing until v0.1.0.

## The problem

The usual way to give an agent a credential is to put it in the agent's environment. Then anything that can steer the agent can also steer the credential out: a prompt injection in a page it reads, a tool's output, a confused plan. And once a key has left, nobody knows where it went or for how long it works.

What an agent really needs is the action a key allows, and that is what agent-coffer gives it.

## What it does

- **Stores hold secrets at rest.** agent-coffer reads through a `Store` trait. The broker doesn't write secrets, and the file and Keychain stores can put one in for the application (ADR 0005, ADR 0007).
- **Grants:** one holder (a run of an agent, chosen by you), one secret, one tool, one purpose, at most an hour.
- **Redeem at the moment of use,** in your tool code, outside the agent. The secret comes back as a `Secret` that can't be printed, cloned or serialised by accident, and it is overwritten when dropped.
- **Revoke** one grant, everything one holder held, or everything at once.
- **A record you can read back:** grants are revoked and kept rather than deleted, with how often and when they were used. `redeem` returns the grant, so your own audit log can record each use.

## What it leaves to you

- Deciding whether an action is wise is up to your application, which is also the place to approve risky actions.
- Storing secrets is the job of the store. People put secrets there with the store's own tools or through the application, which can put them in the file or Keychain store.
- Once your tool code has a secret, protecting it is up to that code, so it helps to keep that code small.

## Stores

| Store | Status | Protection |
|---|---|---|
| `FileStore`: a `name = value` file | Available | The operating system's: it turns away a file that others can read (`chmod 600`). Every program running as the file's owner can still read it, and it is plaintext on disk. Suited to development and to a single machine you control. |
| `KeychainStore`: the macOS Keychain, with the `keychain` feature | Available on macOS | The operating system's: encrypted at rest, locked when the user is logged out, and readable without asking only by the program that put the secret there, so it can `put` as well as read. It needs no setup. A program known by an Apple developer signature keeps access across updates; an unsigned build is asked about again after a rebuild that changes it, once per item, so `KeychainStore::bundled` keeps every secret in one item. |
| `GoogleStore`: Google Cloud Secret Manager, with the `google` feature | Available | Google's: encrypted at rest, versioned, every read in the project's access log. Signs in as a person with `gcloud auth application-default login` on a workstation, or as the machine's own service account on Google Cloud; service account key files aren't accepted. Values aren't cached. |

## Use

```rust,ignore
use std::time::Duration;
use agent_coffer::{Coffer, FileStore, GrantRequest};

// Once, in your migration step, as the role that owns the database:
agent_coffer::schema::migrate(&mut owner_client).await?;
owner_client.batch_execute(&agent_coffer::schema::grant_sql("app")).await?;
// Or schema::migrate_in(&tx) inside your own migration's transaction.

let coffer = Coffer::new(FileStore::new("/home/app/.config/app/secrets"), pool);

// When a run starts that may send email:
coffer.grant(&GrantRequest {
    secret: "support_mailbox",
    holder: "run-7",
    tool: "send_email",
    purpose: "reply to customers in the support queue",
    ttl: Duration::from_secs(15 * 60),
}).await?;

// In the send_email tool, outside the agent's sandbox:
let (password, grant) = coffer.redeem("run-7", "send_email", "support_mailbox").await?;
smtp.login("support", password.expose()).await?;
audit.record("secret.used", &grant.id);

// When the run ends, or its agent is stopped:
coffer.revoke_holder("run-7", "run ended").await?;
```

### The macOS Keychain

```rust,ignore
use agent_coffer::{Coffer, KeychainStore, Secret};

// Every secret in one Keychain item, so macOS asks about one item (ADR 0006);
// KeychainStore::new keeps one item per secret.
let store = KeychainStore::bundled("com.example.support-desk");
// From your own settings form, and not from an agent:
store.put("support_mailbox", &Secret::new(typed_in)).await?;
let coffer = Coffer::new(store, pool);
```

### Google Cloud Secret Manager

```toml
agent-coffer = { version = "0.0", features = ["google"] }
```

```rust,ignore
use agent_coffer::{Coffer, Credentials, GoogleStore};

// The person's own sign-in on a workstation (gcloud auth application-default
// login), or the machine's service account on Google Cloud.
let store = GoogleStore::new("acme-support", Credentials::find().await?);
store.names().await?; // at start: reachable, and what it holds
let coffer = Coffer::new(store, pool);
```

The secret `support_mailbox` is the latest version of `projects/acme-support/secrets/support_mailbox`. Put one there with `printf %s "$VALUE" | gcloud secrets create support_mailbox --data-file=-`. The account that reads needs the role Secret Manager Secret Accessor, and Secret Manager Viewer for `names()`.

## Developing

```sh
docker compose up -d --wait   # Postgres for the tests, on 127.0.0.1:5436
cargo test --all-features
```

Design records are in [docs/decisions/](docs/decisions/). License: Apache 2.0.
