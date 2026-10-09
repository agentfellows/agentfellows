//! `agent-post`: runs the server, manages keys, and is a command-line client.
//!
//! Server commands work on the database file directly:
//!   agent-post init       [--db FILE]                create the database and print a key
//!   agent-post namespace create NAME [--db FILE]   a new namespace, and its first key
//!   agent-post namespace list [--db FILE]
//!   agent-post key list [--db FILE] [--namespace NS]
//!   agent-post key revoke ID [--db FILE] [--namespace NS]
//!   agent-post key create [--db FILE] [--namespace NS] [--name NAME] [--address ADDRESS]
//!                                                  print another key; with an
//!                                                  address, a key for it only
//!   agent-post serve      [--db FILE] [--addr HOST:PORT]
//!
//! Client commands go through the API, with AGENT_POST_URL (default
//! http://127.0.0.1:7340) and AGENT_POST_KEY:
//!   agent-post address add ADDRESS | address list
//!   agent-post channel add NAME | channel list | channel join NAME ADDRESS
//!                   | channel leave NAME ADDRESS
//!   agent-post thread THREAD                       a thread's messages, in order
//!   agent-post room add NAME [--topic TOPIC] | room list | room join NAME ADDRESS
//!                   | room leave NAME ADDRESS
//!   agent-post room post NAME --from A --body TEXT [--mention B,C] [--thread T]
//!   agent-post room read NAME [--after MSG]        a room's posts (RFC 0008)
//!   agent-post limits | limits set NAME=VALUE...   the namespace's limits (RFC 0003)
//!   agent-post wakes [--after ID]                  wakes emitted after ID
//!   agent-post send --from A --to B --body TEXT [--kind KIND] [--key DEDUP]
//!                   [--thread T] [--reply-to MSG]
//!   agent-post inbox ADDRESS [--state STATE]       list, changing nothing
//!   agent-post fetch ADDRESS                       take new mail, marking it read
//!   agent-post ack ADDRESS MSG...

use std::process::ExitCode;

use agent_post::store::{DEFAULT_NAMESPACE, Store};
use agent_post_client::{Client, Send};
use serde_json::{Value, json};

const DEFAULT_DB: &str = "agent-post.db";
const DEFAULT_ADDR: &str = "127.0.0.1:7340";

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match words.as_slice() {
        ["init", rest @ ..] => init(rest).await,
        ["key", "create", rest @ ..] => key_create(rest).await,
        ["key", "list", rest @ ..] => key_list(rest).await,
        ["key", "revoke", id, rest @ ..] => key_revoke(id, rest).await,
        ["namespace", "create", name, rest @ ..] => namespace_create(name, rest).await,
        ["namespace", "list", rest @ ..] => namespace_list(rest).await,
        ["serve", rest @ ..] => serve(rest).await,
        ["address", "add", address] => {
            client(|c| async move { Ok(json!({ "created": c.put_address(address).await? })) }).await
        }
        ["address", "list"] => {
            client(|c| async move {
                Ok(json!(c.addresses().await?.iter().map(|a| json!({
            "address": a.address, "unread": a.unread, "unacknowledged": a.unacknowledged
        })).collect::<Vec<_>>()))
            })
            .await
        }
        ["channel", "add", name] => client(|c| async move { Ok(json!({ "created": c.put_channel(name).await? })) }).await,
        ["channel", "list"] => client(|c| async move {
            Ok(json!(c.channels().await?.iter().map(|ch| json!({ "name": ch.name, "members": ch.members })).collect::<Vec<_>>()))
        }).await,
        ["channel", "join", name, address] => client(|c| async move { Ok(json!({ "added": c.add_member(name, address).await? })) }).await,
        ["channel", "leave", name, address] => client(|c| async move { Ok(json!({ "removed": c.remove_member(name, address).await? })) }).await,
        ["thread", thread] => client(|c| async move {
            Ok(json!(c.thread(thread, Some(500)).await?.iter().map(|m| json!({
                "id": m.id, "from": m.sender, "to": m.recipient, "kind": m.kind, "body": m.body, "hops": m.hops, "accepted_at": m.accepted_at
            })).collect::<Vec<_>>()))
        }).await,
        ["limits"] => client(|c| async move { Ok(json!(c.limits().await?)) }).await,
        ["limits", "set", changes @ ..] if !changes.is_empty() => {
            let changes: Vec<String> = changes.iter().map(|s| s.to_string()).collect();
            client(|c| async move {
                let mut limits = serde_json::to_value(c.limits().await?).unwrap_or_default();
                for change in &changes {
                    let (name, value) = change.split_once('=').unwrap_or((change, ""));
                    let value: i64 = value.parse().map_err(|_| transport(format!("{change}: use NAME=NUMBER")))?;
                    limits[name] = json!(value);
                }
                let limits = serde_json::from_value(limits).map_err(|e| transport(e.to_string()))?;
                Ok(json!(c.set_limits(&limits).await?))
            })
            .await
        }
        ["wakes", rest @ ..] => {
            let after: i64 = flag(rest, "--after").and_then(|a| a.parse().ok()).unwrap_or(0);
            client(|c| async move {
                Ok(json!(c.wakes(after, Some(500)).await?.iter().map(|w| json!({
                    "id": w.id, "address": w.address, "deliveries": w.deliveries, "emitted_at": w.emitted_at
                })).collect::<Vec<_>>()))
            })
            .await
        }
        ["room", "add", name, rest @ ..] => {
            let topic = flag(rest, "--topic");
            client(|c| async move { Ok(json!({ "created": c.put_room(name, topic.as_deref()).await? })) }).await
        }
        ["room", "list"] => client(|c| async move {
            Ok(json!(c.rooms(None).await?.iter().map(|r| json!({
                "name": r.name, "topic": r.topic, "members": r.members, "posts": r.posts
            })).collect::<Vec<_>>()))
        })
        .await,
        ["room", "join", name, address] => {
            client(|c| async move { Ok(json!({ "added": c.add_room_member(name, address).await? })) }).await
        }
        ["room", "leave", name, address] => {
            client(|c| async move { Ok(json!({ "removed": c.remove_room_member(name, address).await? })) }).await
        }
        ["room", "post", name, rest @ ..] => room_post(name, rest).await,
        ["room", "read", name, rest @ ..] => {
            let after = flag(rest, "--after");
            client(|c| async move {
                Ok(json!(c.posts(name, after.as_deref(), Some(500)).await?.iter().map(|m| json!({
                    "id": m.id, "from": m.sender, "mentions": m.mentions, "thread": m.thread,
                    "body": m.body, "accepted_at": m.accepted_at
                })).collect::<Vec<_>>()))
            })
            .await
        }
        ["send", rest @ ..] => send(rest).await,
        ["inbox", address, rest @ ..] => {
            let state = flag(rest, "--state");
            client(|c| async move {
                Ok(deliveries(
                    &c.inbox(address, state.as_deref(), Some(500)).await?,
                ))
            })
            .await
        }
        ["fetch", address] => {
            client(|c| async move { Ok(deliveries(&c.fetch(address, Some(500)).await?)) }).await
        }
        ["ack", address, ids @ ..] if !ids.is_empty() => {
            let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
            client(|c| async move { Ok(json!({ "acknowledged": c.ack(address, &ids).await? })) })
                .await
        }
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

const USAGE: &str =
    "usage: agent-post init | namespace create|list | key create|list|revoke | serve | address add|list | channel add|list|join|leave
       | thread | room add|list|join|leave|post|read | limits [set] | wakes | send | inbox | fetch | ack
(see the top of server/src/main.rs, or the README, for the flags)";

/// The value after `name` in `args`, if given.
fn flag(args: &[&str], name: &str) -> Option<String> {
    args.iter()
        .position(|a| *a == name)
        .and_then(|i| args.get(i + 1))
        .map(|s| s.to_string())
}

/// The database for a log line: a Postgres URL without its password.
fn describe(location: &str) -> String {
    match location.split_once('@') {
        Some((_, host)) if location.starts_with("postgres") => format!("postgres://…@{host}"),
        _ => location.to_string(),
    }
}

/// The database: a SQLite file's path, or a `postgres://` URL (RFC 0006).
/// `--db`, else `AGENT_POST_DB`, else `agent-post.db`.
fn db_path(args: &[&str]) -> String {
    flag(args, "--db")
        .or_else(|| std::env::var("AGENT_POST_DB").ok())
        .unwrap_or(DEFAULT_DB.to_string())
}

async fn init(args: &[&str]) -> Result<(), String> {
    let store = Store::open(&db_path(args))
        .await
        .map_err(|e| e.to_string())?;
    store
        .create_namespace(DEFAULT_NAMESPACE)
        .await
        .map_err(|e| e.to_string())?;
    let key = store
        .create_key(DEFAULT_NAMESPACE, "init")
        .await
        .map_err(|e| e.to_string())?;
    eprintln!("Created the {DEFAULT_NAMESPACE:?} namespace. Its key, shown only now:");
    println!("{key}");
    Ok(())
}

async fn key_create(args: &[&str]) -> Result<(), String> {
    let store = Store::open(&db_path(args))
        .await
        .map_err(|e| e.to_string())?;
    let name = flag(args, "--name").unwrap_or("unnamed".to_string());
    let namespace = namespace_of(&store, args).await?;
    let key = match flag(args, "--address") {
        Some(address) => store.create_address_key(&namespace, &address, &name).await,
        None => store.create_key(&namespace, &name).await,
    }
    .map_err(|e| e.to_string())?;
    println!("{key}");
    Ok(())
}

/// `--namespace`, which must exist, or the default one.
async fn namespace_of(store: &Store, args: &[&str]) -> Result<String, String> {
    let namespace = flag(args, "--namespace").unwrap_or(DEFAULT_NAMESPACE.to_string());
    if !store
        .namespace_exists(&namespace)
        .await
        .map_err(|e| e.to_string())?
    {
        return Err(format!(
            "no namespace {namespace:?}: make it with `agent-post namespace create`"
        ));
    }
    Ok(namespace)
}

async fn key_list(args: &[&str]) -> Result<(), String> {
    let store = Store::open(&db_path(args))
        .await
        .map_err(|e| e.to_string())?;
    let namespace = namespace_of(&store, args).await?;
    let keys = store.keys(&namespace).await.map_err(|e| e.to_string())?;
    println!(
        "{}",
        serde_json::to_string_pretty(&keys).unwrap_or_default()
    );
    Ok(())
}

async fn key_revoke(id: &str, args: &[&str]) -> Result<(), String> {
    let store = Store::open(&db_path(args))
        .await
        .map_err(|e| e.to_string())?;
    let namespace = namespace_of(&store, args).await?;
    let revoked = store
        .revoke_key(&namespace, id)
        .await
        .map_err(|e| e.to_string())?;
    println!("{}", json!({ "revoked": revoked }));
    Ok(())
}

async fn namespace_create(name: &str, args: &[&str]) -> Result<(), String> {
    agent_post::model::address(name).map_err(|e| e.to_string())?;
    let store = Store::open(&db_path(args))
        .await
        .map_err(|e| e.to_string())?;
    if store
        .namespace_exists(name)
        .await
        .map_err(|e| e.to_string())?
    {
        return Err(format!("namespace {name:?} exists already"));
    }
    store
        .create_namespace(name)
        .await
        .map_err(|e| e.to_string())?;
    let key = store
        .create_key(name, "first")
        .await
        .map_err(|e| e.to_string())?;
    eprintln!("Created the {name:?} namespace. Its key, shown only now:");
    println!("{key}");
    Ok(())
}

async fn namespace_list(args: &[&str]) -> Result<(), String> {
    let store = Store::open(&db_path(args))
        .await
        .map_err(|e| e.to_string())?;
    let names = store.namespaces().await.map_err(|e| e.to_string())?;
    println!(
        "{}",
        serde_json::to_string_pretty(&names).unwrap_or_default()
    );
    Ok(())
}

async fn serve(args: &[&str]) -> Result<(), String> {
    let path = db_path(args);
    let store = Store::open(&path).await.map_err(|e| e.to_string())?;
    let addr = flag(args, "--addr").unwrap_or(DEFAULT_ADDR.to_string());
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|e| format!("listen on {addr}: {e}"))?;
    eprintln!(
        "agent-post: serving on http://{addr}, database {}",
        describe(&path)
    );
    agent_post::server::serve(store, listener, async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await
    .map_err(|e| e.to_string())
}

async fn send(args: &[&str]) -> Result<(), String> {
    let need = |name: &str| flag(args, name).ok_or(format!("send needs {name}"));
    let (from, to, body) = (need("--from")?, need("--to")?, need("--body")?);
    let kind = flag(args, "--kind").unwrap_or("note".to_string());
    // Without a key, a fresh one per call: retrying the command sends again.
    let dedup = flag(args, "--key")
        .unwrap_or_else(|| format!("cli-{}-{}", std::process::id(), now_nanos()));
    let mut message = Send::new(&dedup, &from, &to, &kind, &body);
    if let Some(thread) = flag(args, "--thread") {
        message = message.thread(&thread);
    }
    if let Some(reply) = flag(args, "--reply-to") {
        message = message.in_reply_to(&reply);
    }
    client(|c| async move {
        let sent = c.send(&message).await?;
        Ok(json!({ "id": sent.message.id, "thread": sent.message.thread, "hops": sent.message.hops, "duplicate": sent.duplicate }))
    })
    .await
}

async fn room_post(room: &str, args: &[&str]) -> Result<(), String> {
    let need = |name: &str| flag(args, name).ok_or(format!("room post needs {name}"));
    let (from, body) = (need("--from")?, need("--body")?);
    let dedup = flag(args, "--key")
        .unwrap_or_else(|| format!("cli-{}-{}", std::process::id(), now_nanos()));
    let mut post = agent_post_client::Post::new(&dedup, &from, &body);
    for name in flag(args, "--mention")
        .unwrap_or_default()
        .split(',')
        .filter(|n| !n.is_empty())
    {
        post = post.mention(name);
    }
    if let Some(thread) = flag(args, "--thread") {
        post = post.thread(&thread);
    }
    let room = room.to_string();
    client(|c| async move {
        let sent = c.post(&room, &post).await?;
        Ok(json!({ "id": sent.message.id, "mentions": sent.message.mentions, "duplicate": sent.duplicate }))
    })
    .await
}

fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn deliveries(list: &[agent_post_client::Delivery]) -> Value {
    json!(list
        .iter()
        .map(|d| json!({
            "id": d.message.id, "state": d.state, "from": d.message.sender, "thread": d.message.thread,
            "kind": d.message.kind, "body": d.message.body, "accepted_at": d.message.accepted_at
        }))
        .collect::<Vec<_>>())
}

/// Runs a client call with the environment's server and key, and prints its
/// result as JSON.
async fn client<F, Fut>(call: F) -> Result<(), String>
where
    F: FnOnce(Client) -> Fut,
    Fut: std::future::Future<Output = Result<Value, agent_post_client::Error>>,
{
    let url = std::env::var("AGENT_POST_URL").unwrap_or(format!("http://{DEFAULT_ADDR}"));
    let key = std::env::var("AGENT_POST_KEY")
        .map_err(|_| "set AGENT_POST_KEY to a key from `agent-post init`".to_string())?;
    let value = call(Client::new(&url, &key))
        .await
        .map_err(|e| e.to_string())?;
    println!(
        "{}",
        serde_json::to_string_pretty(&value).unwrap_or_default()
    );
    Ok(())
}

/// A client-side error, for a command's own mistakes.
fn transport(message: String) -> agent_post_client::Error {
    agent_post_client::Error::Transport(message)
}
