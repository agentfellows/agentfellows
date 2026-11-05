//! A connection's upkeep (RFC 0016): what keeps a connection working day
//! after day, beside its keys and its switches.
//!
//! **A sign-in that stopped working.** A service's sign-in can lapse: its
//! refresh token revoked or expired, the app it signed in with removed, or
//! the service refusing the token outright. The broker then answers a call
//! with words ending in "sign in again". The first such answer records the
//! lapse and tells the project's people once; the connection's listing
//! says so until a call works again or a person signs in again, which
//! clears it and the notice.
//!
//! **Limits on a connection's calls.** A project sets how many calls of a
//! connection one run may make, and how many all its runs and the
//! application may make in a day, for any connection, an MCP server's
//! too. A run that loops on a service is refused at its limit, not left
//! to hammer it. Until a person sets them, the defaults hold. A
//! connector's own limits, its manifest's, still apply beside them.

use agent_herald::{Notice, Severity};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::GenericClient;

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::{connectors, notices};

/// The words every answer a person must sign in again for ends with: the
/// broker's, when it cannot refresh or read a sign-in, and when the
/// service refuses one.
pub const SIGN_IN_AGAIN: &str = "sign in again";

/// How many calls of one connection a run may make, until a person sets
/// another number.
pub const DEFAULT_PER_RUN: i32 = 50;

/// How many calls of one connection a project may make in a day, until a
/// person sets another number.
pub const DEFAULT_PER_DAY: i32 = 500;

/// The most either limit may be: high enough for any real use, low enough
/// to stay a limit.
pub const MAX_LIMIT: i32 = 100_000;

/// The connection a tool belongs to: `linear` for `linear.list_issues`.
pub fn connection_of(tool: &str) -> &str {
    tool.split_once('.').map_or(tool, |(c, _)| c)
}

/// Whether a failed call's answer means a person must sign in again.
pub fn needs_sign_in(why: &str) -> bool {
    why.contains(SIGN_IN_AGAIN)
}

/// The connection's name for people: an MCP server's title, a connector's,
/// or the connection's own name.
pub async fn title_of<C: GenericClient>(c: &C, project_id: &str, connection: &str) -> String {
    if let Ok(Some(row)) = c
        .query_opt(
            "SELECT title FROM agent_runtime.mcp_servers WHERE project_id::text = $1 AND name = $2",
            &[&project_id, &connection],
        )
        .await
    {
        return row.get(0);
    }
    match crate::connectors::connection(c, project_id, connection).await {
        Ok((_, k)) => k.title.to_string(),
        Err(_) => connection.to_string(),
    }
}

/// Who records what the server notices itself.
fn system() -> Actor {
    Actor {
        kind: "system".into(),
        id: "fella-server".into(),
    }
}

fn sign_in_key(project_id: &str, connection: &str) -> String {
    format!("sign_in:{project_id}:{connection}")
}

/// The connection whose sign-in `connection` uses: the one it takes its
/// keys from, or itself, an MCP server's included.
pub async fn sign_in_holder<C: GenericClient>(
    c: &C,
    project_id: &str,
    connection: &str,
) -> Result<String, Error> {
    match connectors::connection(c, project_id, connection).await {
        Ok((k, _)) => Ok(k.keys().to_string()),
        Err(Error::NotFound(_)) => Ok(connection.to_string()),
        Err(e) => Err(e),
    }
}

/// A connection whose sign-in stopped working: why, and since when.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Lapsed {
    pub connection: String,
    pub why: String,
    #[serde(
        serialize_with = "crate::time::serialize",
        deserialize_with = "crate::time::deserialize"
    )]
    pub since: chrono::DateTime<chrono::Utc>,
}

/// Every connection of the project whose sign-in stopped working.
pub async fn lapsed<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Lapsed>, Error> {
    let rows = c
        .query(
            "SELECT connection, why, since FROM agent_runtime.sign_ins_lapsed
             WHERE project_id::text = $1 ORDER BY connection",
            &[&project_id],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| Lapsed {
            connection: r.get(0),
            why: r.get(1),
            since: r.get(2),
        })
        .collect())
}

/// What a connection's call answered, for its upkeep: a sign-in that
/// stopped working is recorded and told of once; a call that worked
/// clears a lapse. `title` names the connection in the notice.
pub async fn after_call(
    pool: &Pool,
    project_id: &str,
    connection: &str,
    title: &str,
    answer: &Result<Value, String>,
) -> Result<(), Error> {
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    // A sign-in shared by several connections lapses once, on the one
    // that holds it (RFC 0017).
    let holder = sign_in_holder(&*tx, project_id, connection).await?;
    let connection = holder.as_str();
    match answer {
        Err(why) if needs_sign_in(why) => {
            let new = tx
                .execute(
                    "INSERT INTO agent_runtime.sign_ins_lapsed (project_id, connection, why)
                     VALUES ($1::text::uuid, $2, $3) ON CONFLICT DO NOTHING",
                    &[&project_id, &connection, why],
                )
                .await?
                == 1;
            if new {
                audit::append(
                    &tx,
                    project_id,
                    Entry {
                        actor: system(),
                        action: "connection.sign_in_lapsed".into(),
                        target_kind: "connection".into(),
                        target_id: connection.into(),
                        data: audit::data(&json!({ "why": why })),
                    },
                )
                .await?;
                let notice = Notice::new(
                    "connection.sign_in_lapsed",
                    Severity::Action,
                    &format!("{title} needs you to sign in again"),
                )
                .body(&format!(
                    "Agents cannot use {title} until you do. It said: {why}"
                ))
                .key(&sign_in_key(project_id, connection));
                let people = notices::people_of(&*tx, project_id).await?;
                notices::tell(&*tx, &people, &notice).await?;
            }
        }
        Ok(_) => clear(&tx, project_id, connection).await?,
        Err(_) => {}
    }
    tx.commit().await?;
    Ok(())
}

/// A connection works again, or a person signed in again: its lapse and
/// its notice end.
pub async fn clear(
    tx: &tokio_postgres::Transaction<'_>,
    project_id: &str,
    connection: &str,
) -> Result<(), Error> {
    let holder = sign_in_holder(tx, project_id, connection).await?;
    let connection = holder.as_str();
    let gone = tx
        .execute(
            "DELETE FROM agent_runtime.sign_ins_lapsed
             WHERE project_id::text = $1 AND connection = $2",
            &[&project_id, &connection],
        )
        .await?;
    if gone > 0 {
        notices::acknowledge(tx, &sign_in_key(project_id, connection)).await?;
    }
    Ok(())
}

/// A connection's limits on calls: a run's and a day's, and whether a
/// person set them or the defaults hold.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Limits {
    pub per_run: i32,
    pub per_day: i32,
    /// A person set them; otherwise these are the defaults.
    pub set: bool,
}

impl Limits {
    pub const DEFAULT: Limits = Limits {
        per_run: DEFAULT_PER_RUN,
        per_day: DEFAULT_PER_DAY,
        set: false,
    };
}

/// The connection's limits as they stand.
pub async fn limits<C: GenericClient>(
    c: &C,
    project_id: &str,
    connection: &str,
) -> Result<Limits, Error> {
    let row = c
        .query_opt(
            "SELECT per_run, per_day FROM agent_runtime.connection_limits
             WHERE project_id::text = $1 AND connection = $2",
            &[&project_id, &connection],
        )
        .await?;
    Ok(row.map_or(Limits::DEFAULT, |r| Limits {
        per_run: r.get(0),
        per_day: r.get(1),
        set: true,
    }))
}

/// A person sets the connection's limits, recorded as
/// `connection.limits_set`.
pub async fn set_limits(
    tx: &tokio_postgres::Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    connection: &str,
    per_run: i32,
    per_day: i32,
) -> Result<Limits, Error> {
    for (name, n) in [("per_run", per_run), ("per_day", per_day)] {
        if !(1..=MAX_LIMIT).contains(&n) {
            return Err(Error::Invalid(format!("{name} is from 1 to {MAX_LIMIT}")));
        }
    }
    if per_run > per_day {
        return Err(Error::Invalid(
            "per_run is at most per_day: a run's calls are among the day's".into(),
        ));
    }
    tx.execute(
        "INSERT INTO agent_runtime.connection_limits (project_id, connection, per_run, per_day)
         VALUES ($1::text::uuid, $2, $3, $4)
         ON CONFLICT (project_id, connection)
         DO UPDATE SET per_run = $3, per_day = $4, set_at = now()",
        &[&project_id, &connection, &per_run, &per_day],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "connection.limits_set".into(),
            target_kind: "connection".into(),
            target_id: connection.into(),
            data: audit::data(&json!({ "per_day": per_day, "per_run": per_run })),
        },
    )
    .await?;
    Ok(Limits {
        per_run,
        per_day,
        set: true,
    })
}

/// Which limit a call would go past.
#[derive(Clone, Debug, PartialEq)]
pub enum Over {
    /// The run made its limit of the connection's calls.
    Run(i32),
    /// The project made its day's limit.
    Day(i32),
}

impl Over {
    /// Why the call is refused, for the agent or the application to read.
    pub fn why(&self, title: &str) -> String {
        match self {
            Over::Run(n) => format!(
                "{title} allows {n} calls in one run, and this run has made them: finish with what you have, or say what is left"
            ),
            Over::Day(n) => {
                format!("{title} allows {n} calls a day, and they are made: try again tomorrow")
            }
        }
    }
}

/// Whether one more call of `connection` goes past its limits: the run's
/// calls that ran, with `run_id`, and the day's, agents' and the
/// application's together, as the connector limits count them.
pub async fn over<C: GenericClient>(
    c: &C,
    project_id: &str,
    run_id: Option<&str>,
    connection: &str,
) -> Result<Option<Over>, Error> {
    let l = limits(c, project_id, connection).await?;
    let like = format!("{}.%", like_escape(connection));
    let row = c
        .query_one(
            "SELECT
                 (SELECT count(*) FROM agent_runtime.tool_calls
                  WHERE run_id::text = $2 AND tool LIKE $3 AND refused_by IS NULL),
                 (SELECT count(*) FROM agent_runtime.tool_calls
                  WHERE project_id::text = $1 AND tool LIKE $3 AND refused_by IS NULL
                    AND created_at > now() - interval '1 day')
               + (SELECT count(*) FROM agent_runtime.audit_events
                  WHERE company_id::text = $1 AND action = 'connector.called' AND target_id = $4
                    AND occurred_at > now() - interval '1 day')",
            &[&project_id, &run_id.unwrap_or(""), &like, &connection],
        )
        .await?;
    let (in_run, in_day): (i64, i64) = (row.get(0), row.get(1));
    Ok(if run_id.is_some() && in_run >= i64::from(l.per_run) {
        Some(Over::Run(l.per_run))
    } else if in_day >= i64::from(l.per_day) {
        Some(Over::Day(l.per_day))
    } else {
        None
    })
}

/// Tells the project's people, once a run or a day, that a limit was
/// reached: a run that loops on a service is worth a look.
pub async fn tell_over(
    pool: &Pool,
    project_id: &str,
    run_id: Option<&str>,
    connection: &str,
    title: &str,
    over: &Over,
) -> Result<(), Error> {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let (key, severity, words) = match over {
        Over::Run(n) => (
            format!(
                "limit:{project_id}:{connection}:run:{}",
                run_id.unwrap_or("")
            ),
            Severity::Info,
            format!("A run made its {n} calls of {title}"),
        ),
        Over::Day(n) => (
            format!("limit:{project_id}:{connection}:day:{today}"),
            Severity::Action,
            format!("{title}'s {n} calls for today are made"),
        ),
    };
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    // Told once: the first to record the key tells.
    let first = tx
        .execute(
            "INSERT INTO agent_runtime.connection_limits_told (key) VALUES ($1)
             ON CONFLICT DO NOTHING",
            &[&key],
        )
        .await?
        == 1;
    if first {
        let mut notice = Notice::new("connection.limit_reached", severity, &words)
            .body(&over.why(title))
            .key(&key);
        if let Some(run) = run_id {
            notice = notice.link(&format!("/runs/{run}"));
        }
        let people = notices::people_of(&*tx, project_id).await?;
        notices::tell(&*tx, &people, &notice).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// `text` safe inside a LIKE pattern: its `%`, `_` and `\` matched as
/// themselves.
fn like_escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_belongs_to_the_connection_before_its_dot() {
        assert_eq!(connection_of("linear.list_issues"), "linear");
        assert_eq!(connection_of("google_drive.files"), "google_drive");
        assert_eq!(connection_of("plain"), "plain");
    }

    #[test]
    fn the_brokers_words_say_when_to_sign_in_again() {
        assert!(needs_sign_in(
            "linear needs a person to sign in again (signing in: 400: invalid_grant)"
        ));
        assert!(needs_sign_in(
            "the server refused the sign-in: sign in again"
        ));
        assert!(!needs_sign_in("linear: 404: no such issue"));
    }

    #[test]
    fn a_limit_says_what_to_do() {
        assert!(Over::Run(50).why("Linear").contains("50 calls in one run"));
        assert!(Over::Day(500).why("Linear").contains("try again tomorrow"));
    }

    #[test]
    fn a_connections_name_matches_itself_in_like() {
        assert_eq!(like_escape("google_drive"), "google\\_drive");
    }
}
