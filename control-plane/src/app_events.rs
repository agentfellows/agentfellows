//! An application's own events in the project's audit chain (RFC 0008).
//!
//! The chain is the project's one record of who did what. An application
//! built on the server has things happen that the server never sees: a
//! person signing in to the application's page, a page edited, a backup
//! taken. It records them here, so the project's history is one list.
//!
//! The server cannot know that the application's account of who acted is
//! true, so the chain does not claim it. The actor of the event in the
//! chain is the caller, the API key that asserted it, and the actor the
//! application names is kept in the event's data as `by`. A reader sees
//! both: which key said it, and who it says acted.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio_postgres::Transaction;

use crate::Error;
use crate::audit::{self, Actor, Entry, Event};

/// The most events in one request.
pub const MAX_EVENTS: usize = 100;

/// The longest an application's data may be, as JSON text, in bytes.
pub const MAX_DATA: usize = 64 * 1024;

/// One event the application asks to record.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NewEvent {
    /// Who the application says acted. Kept in the data as `by`.
    pub actor: Actor,
    /// `noun.verb`, lower-case words joined by dots and underscores.
    pub action: String,
    pub target_kind: String,
    pub target_id: String,
    /// The application's own details, an object without a `by` field.
    #[serde(default)]
    pub data: Option<Value>,
}

/// Records `events` in order in the project's chain, through `tx` and so
/// in one transaction: all or none. `caller` is the key (or person) that
/// asked, and is the actor the chain shows. Nothing else is recorded about
/// the batch.
pub async fn record(
    tx: &Transaction<'_>,
    caller: &Actor,
    project_id: &str,
    events: &[NewEvent],
) -> Result<Vec<Event>, Error> {
    if events.is_empty() || events.len() > MAX_EVENTS {
        return Err(Error::Invalid(format!(
            "a request records 1 to {MAX_EVENTS} events"
        )));
    }
    // Everything is checked before the first is written.
    let entries = events
        .iter()
        .enumerate()
        .map(|(i, e)| {
            entry_of(caller, e).map_err(|why| Error::Invalid(format!("event {i}: {why}")))
        })
        .collect::<Result<Vec<Entry>, Error>>()?;
    let mut recorded = Vec::with_capacity(entries.len());
    for entry in entries {
        recorded.push(audit::append(tx, project_id, entry).await?);
    }
    Ok(recorded)
}

/// The chain's entry for one event, or why it is refused.
fn entry_of(caller: &Actor, e: &NewEvent) -> Result<Entry, String> {
    if !action_ok(&e.action) {
        return Err(
            "an action is noun.verb, 3 to 100 lower-case letters, digits, dots and underscores"
                .into(),
        );
    }
    for (what, text) in [
        ("actor kind", &e.actor.kind),
        ("actor id", &e.actor.id),
        ("target_kind", &e.target_kind),
        ("target_id", &e.target_id),
    ] {
        let n = text.chars().count();
        if n == 0 || n > 200 {
            return Err(format!("{what} is 1 to 200 characters"));
        }
    }
    let mut data: Map<String, Value> = match &e.data {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(m)) => m.clone(),
        Some(_) => return Err("data is an object".into()),
    };
    if data.contains_key("by") {
        return Err("data has no `by` field: the server keeps the actor there".into());
    }
    if Value::Object(data.clone()).to_string().len() > MAX_DATA {
        return Err(format!("data is at most {} KiB", MAX_DATA / 1024));
    }
    data.insert(
        "by".into(),
        serde_json::to_value(&e.actor).map_err(|e| e.to_string())?,
    );
    Ok(Entry {
        actor: caller.clone(),
        action: e.action.clone(),
        target_kind: e.target_kind.clone(),
        target_id: e.target_id.clone(),
        data: audit::data(&Value::Object(data)),
    })
}

/// `noun.verb`: words of lower-case letters, digits and underscores, at
/// least two, joined by single dots, starting with a letter.
fn action_ok(action: &str) -> bool {
    if !(3..=100).contains(&action.len()) {
        return false;
    }
    let words: Vec<&str> = action.split('.').collect();
    words.len() >= 2
        && words.iter().all(|w| {
            !w.is_empty()
                && w.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
        && action.starts_with(|c: char| c.is_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_are_noun_dot_verb() {
        for good in ["page.edited", "backup.verified", "a.b", "run.step_two.done"] {
            assert!(action_ok(good), "{good}");
        }
        for bad in [
            "page",
            "Page.edited",
            "page..edited",
            ".edited",
            "page.",
            "1a.b",
            "a b.c",
            "",
        ] {
            assert!(!action_ok(bad), "{bad}");
        }
        assert!(!action_ok(&format!("a.{}", "b".repeat(99))));
    }
}
