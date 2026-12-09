//! Admins told of changes to who may act (RFC 0061, section 6). The audit
//! log records every change; the ones that could let someone in who should
//! not be are also told at once, through notices, to every admin but the
//! one who made the change. A notice opens the audit log at its event.
//! They are sent where the change is made, so one made through the API
//! with a key is told as one made in the console is.

use agent_herald::{Notice, Severity};
use deadpool_postgres::Pool;
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{Actor, Event};

/// Where a notice about an audit event opens: the audit log at that event.
pub fn audit_link(seq: i64) -> String {
    format!("/audit?at={seq}")
}

/// The ids of a project's admins who were not removed.
pub async fn admins_of<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<String>, Error> {
    let rows = c
        .query(
            "SELECT id::text FROM agent_runtime.people
             WHERE project_id::text = $1 AND role = 'admin' AND removed_at IS NULL
             ORDER BY created_at",
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

/// Who did something, in words: a person's name, a key's name, or the
/// server's own command.
pub async fn name_of<C: GenericClient>(c: &C, actor: &Actor) -> Result<String, Error> {
    let found = match actor.kind.as_str() {
        "person" => {
            c.query_opt(
                "SELECT name FROM agent_runtime.people WHERE id::text = $1",
                &[&actor.id],
            )
            .await?
        }
        "key" => {
            c.query_opt(
                "SELECT 'the key ' || name FROM agent_runtime.api_keys WHERE id::text = $1",
                &[&actor.id],
            )
            .await?
        }
        // `fella-server invite` and the like name themselves.
        // Plain text, as notices are: no Markdown.
        "system" => return Ok(format!("{} on the server's machine", actor.id)),
        _ => None,
    };
    Ok(found
        .map(|r| r.get(0))
        .unwrap_or_else(|| format!("{} {}", actor.kind, actor.id)))
}

/// Tells every admin of the project but the actor of `event`, in the
/// caller's transaction, with a link to the event in the audit log. A
/// person just invited is not told of their own invite.
pub async fn tell(
    tx: &Transaction<'_>,
    project_id: &str,
    event: &Event,
    severity: Severity,
    title: &str,
    body: &str,
) -> Result<(), Error> {
    let admins: Vec<String> = admins_of(tx, project_id)
        .await?
        .into_iter()
        .filter(|id| !(event.actor.kind == "person" && event.actor.id == *id))
        .filter(|id| !(event.action == "person.invited" && event.target_id == *id))
        .collect();
    if admins.is_empty() {
        return Ok(());
    }
    let notice = Notice::new(&format!("access.{}", event.action), severity, title)
        .body(body)
        .key(&format!("audit:{project_id}:{}", event.seq))
        .link(&audit_link(event.seq));
    crate::notices::tell(tx, &admins, &notice).await?;
    Ok(())
}

/// Whether a key's scopes let it change who may act: keys or people.
pub fn manages_access(scopes: &[String]) -> bool {
    scopes
        .iter()
        .any(|s| s == crate::keys::EVERY_SCOPE || s == "keys:write" || s == "people:write")
}

/// The warnings a key gets before it expires, in days, farthest first.
const EXPIRY_WARNINGS: [i32; 2] = [14, 1];

/// Tells each project's admins of its keys that expire within 14 days, and
/// again within 1, once each: a key records the last warning it gave.
/// Answers how many warnings were given. Run by the server's worker.
pub async fn warn_of_expiring_keys(pool: &Pool) -> Result<usize, Error> {
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let mut told = 0;
    for days in EXPIRY_WARNINGS {
        // Keys in force that expire within `days`, not yet warned so near.
        let rows = tx
            .query(
                "SELECT id::text, project_id::text, name, expires_at FROM agent_runtime.api_keys
                 WHERE revoked_at IS NULL AND replaced_by IS NULL AND expires_at > now()
                   AND expires_at <= now() + make_interval(days => $1)
                   AND (expiry_told IS NULL OR expiry_told > $1)
                 ORDER BY expires_at",
                &[&days],
            )
            .await?;
        for row in rows {
            let id: String = row.get(0);
            let project_id: String = row.get(1);
            let name: String = row.get(2);
            let expires_at: chrono::DateTime<chrono::Utc> = row.get(3);
            let admins = admins_of(&*tx, &project_id).await?;
            let when = expires_at.format("%Y-%m-%d %H:%M UTC");
            let (severity, title) = if days == 1 {
                (
                    Severity::Urgent,
                    format!("The key {name} expires within a day"),
                )
            } else {
                (
                    Severity::Action,
                    format!("The key {name} expires within {days} days"),
                )
            };
            let notice = Notice::new("access.key.expiring", severity, &title)
                .body(&format!(
                    "It stops working at {when}. Rotate it on the API keys page, and give the application the new one."
                ))
                .key(&format!("key:{id}:expiring:{days}"))
                .link("/keys");
            crate::notices::tell(&*tx, &admins, &notice).await?;
            tx.execute(
                "UPDATE agent_runtime.api_keys SET expiry_told = $2 WHERE id::text = $1",
                &[&id, &days],
            )
            .await?;
            told += 1;
        }
    }
    tx.commit().await?;
    Ok(told)
}
