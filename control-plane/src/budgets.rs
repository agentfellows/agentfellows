//! Budgets (RFC 0001, Holds): what the project, a group, a member or a
//! label may spend in a UTC day, week or month. A budget is a hold: a run
//! that one of its budgets has spent is refused at pre-flight with a
//! sentence, and a run that starts is given no more than what its budgets
//! have left.
//!
//! What counts is the ledger: every metered reply, as it was recorded. A
//! group's budget counts its subgroups too, as pausing a group pauses
//! them; a label's counts the runs that carry it, such as every run for
//! one piece of work.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::ledger;
use crate::org;

/// What a caller sets.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NewBudget {
    /// `project`, `group`, `member` or `label`.
    pub scope: String,
    /// The group's or member's id, or the label; none for the project.
    #[serde(default)]
    pub scope_id: String,
    /// `day`, `week` (from Monday) or `month`, in UTC.
    pub period: String,
    pub limit_usd: f64,
}

/// A budget, with what has been spent against it in its current period.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Budget {
    pub id: String,
    pub scope: String,
    pub scope_id: String,
    pub period: String,
    pub limit_usd: f64,
    /// Spent since the period began.
    pub spent_usd: f64,
    #[serde(serialize_with = "crate::time::serialize")]
    pub period_start: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
}

/// When `period` began, as of `now`.
pub fn period_start(period: &str, now: DateTime<Utc>) -> DateTime<Utc> {
    match period {
        "week" => ledger::start_of_week(now),
        "month" => ledger::start_of_month(now),
        _ => ledger::start_of_day(now),
    }
}

/// Whether a label is one: 1 to 100 lower-case letters, digits and
/// `:`, `_`, `.` or `-`, such as `story:42` or `origin:chat`.
pub fn label_ok(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 100
        && label.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b':' | b'_' | b'.' | b'-')
        })
}

const COLUMNS: &str = "id::text, scope, scope_id, period, limit_usd, created_at";

/// Sets a budget, replacing the one for the same scope and period, recorded
/// as `budget.set`.
pub async fn set(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    b: &NewBudget,
    now: DateTime<Utc>,
) -> Result<Budget, Error> {
    if !["day", "week", "month"].contains(&b.period.as_str()) {
        return Err(Error::Invalid(
            "a budget's period is day, week or month".into(),
        ));
    }
    if !(b.limit_usd > 0.0 && b.limit_usd <= 1_000_000.0) {
        return Err(Error::Invalid(
            "a budget is more than $0 and at most $1,000,000".into(),
        ));
    }
    let scope_id = b.scope_id.trim();
    match b.scope.as_str() {
        "project" if scope_id.is_empty() => {}
        "project" => {
            return Err(Error::Invalid(
                "a project's budget names no scope_id".into(),
            ));
        }
        "group" => {
            if !org::groups(tx, project_id)
                .await?
                .iter()
                .any(|g| g.id == scope_id)
            {
                return Err(Error::NotFound(format!("group {scope_id}")));
            }
        }
        "member" => {
            org::member(tx, project_id, scope_id).await?;
        }
        "label" if label_ok(scope_id) => {}
        "label" => {
            return Err(Error::Invalid(
                "a label is 1 to 100 lower-case letters, digits, :, _, . and -".into(),
            ));
        }
        _ => {
            return Err(Error::Invalid(
                "a budget's scope is project, group, member or label".into(),
            ));
        }
    }
    let row = tx
        .query_one(
            &format!(
                "INSERT INTO agent_runtime.budgets (project_id, scope, scope_id, period, limit_usd,
                     created_by_kind, created_by_id)
                 VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7)
                 ON CONFLICT (project_id, scope, scope_id, period)
                 DO UPDATE SET limit_usd = EXCLUDED.limit_usd
                 RETURNING {COLUMNS}"
            ),
            &[
                &project_id,
                &b.scope,
                &scope_id,
                &b.period,
                &b.limit_usd,
                &actor.kind,
                &actor.id,
            ],
        )
        .await?;
    let budget = with_spent(tx, project_id, &row, now).await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "budget.set".into(),
            target_kind: "budget".into(),
            target_id: budget.id.clone(),
            data: audit::data(&serde_json::json!({
                "scope": budget.scope, "scope_id": budget.scope_id,
                "period": budget.period, "limit_usd": budget.limit_usd,
            })),
        },
    )
    .await?;
    Ok(budget)
}

/// Removes a budget, recorded as `budget.removed`.
pub async fn remove(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
) -> Result<(), Error> {
    let n = tx
        .execute(
            "DELETE FROM agent_runtime.budgets WHERE project_id = $1::text::uuid AND id::text = $2",
            &[&project_id, &id],
        )
        .await?;
    if n == 0 {
        return Err(Error::NotFound(format!("budget {id}")));
    }
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "budget.removed".into(),
            target_kind: "budget".into(),
            target_id: id.to_string(),
            data: String::new(),
        },
    )
    .await?;
    Ok(())
}

/// The project's budgets, with what each has spent in its period.
pub async fn list<C: GenericClient>(
    c: &C,
    project_id: &str,
    now: DateTime<Utc>,
) -> Result<Vec<Budget>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {COLUMNS} FROM agent_runtime.budgets WHERE project_id = $1::text::uuid
                 ORDER BY scope, scope_id, period"
            ),
            &[&project_id],
        )
        .await?;
    let mut out = Vec::new();
    for r in &rows {
        out.push(with_spent(c, project_id, r, now).await?);
    }
    Ok(out)
}

/// The budgets a run of `member` with `labels` counts against: the
/// project's, its member's, its group's and every group's above, and its
/// labels'.
pub async fn covering<C: GenericClient>(
    c: &C,
    project_id: &str,
    member: &org::Member,
    labels: &[String],
    now: DateTime<Utc>,
) -> Result<Vec<Budget>, Error> {
    let mut groups = Vec::new();
    if let Some(g) = &member.place.group_id {
        let all = org::groups(c, project_id).await?;
        let mut at = Some(g.clone());
        while let Some(id) = at {
            at = all
                .iter()
                .find(|x| x.id == id)
                .and_then(|x| x.input.parent_id.clone());
            groups.push(id);
        }
    }
    let rows = c
        .query(
            &format!(
                "SELECT {COLUMNS} FROM agent_runtime.budgets
                 WHERE project_id = $1::text::uuid
                   AND (scope = 'project'
                        OR (scope = 'member' AND scope_id = $2)
                        OR (scope = 'group' AND scope_id = ANY($3))
                        OR (scope = 'label' AND scope_id = ANY($4)))
                 ORDER BY scope, scope_id, period"
            ),
            &[&project_id, &member.id, &groups, &labels],
        )
        .await?;
    let mut out = Vec::new();
    for r in &rows {
        out.push(with_spent(c, project_id, r, now).await?);
    }
    Ok(out)
}

/// A budget's row, with what has been spent against it since its period
/// began.
async fn with_spent<C: GenericClient>(
    c: &C,
    project_id: &str,
    r: &tokio_postgres::Row,
    now: DateTime<Utc>,
) -> Result<Budget, Error> {
    let (scope, scope_id, period): (String, String, String) = (r.get(1), r.get(2), r.get(3));
    let start = period_start(&period, now);
    // The ledger's spend since the start, narrowed by the scope. A group's
    // counts the agents now in it or its subgroups.
    let row = c
        .query_one(
            "WITH RECURSIVE under (id) AS (
                 SELECT id FROM agent_runtime.groups
                 WHERE $2 = 'group' AND id::text = $3 AND project_id = $1::text::uuid
                 UNION SELECT g.id FROM agent_runtime.groups g JOIN under u ON g.parent_id = u.id
             )
             SELECT coalesce(sum(l.cost_usd), 0)::float8
             FROM agent_runtime.ledger_entries l
             JOIN agent_runtime.runs r ON r.id = l.run_id
             JOIN agent_runtime.members m ON m.id = l.agent_id
             WHERE l.company_id = $1::text::uuid AND l.occurred_at >= $4
               AND CASE $2
                   WHEN 'project' THEN true
                   WHEN 'member' THEN l.agent_id::text = $3
                   WHEN 'group' THEN m.group_id IN (SELECT id FROM under)
                   WHEN 'label' THEN $3 = ANY(r.labels)
                   ELSE false
               END",
            &[&project_id, &scope, &scope_id, &start],
        )
        .await?;
    Ok(Budget {
        id: r.get(0),
        scope,
        scope_id,
        period,
        limit_usd: r.get(4),
        spent_usd: row.get(0),
        period_start: start,
        created_at: r.get(5),
    })
}

/// What a budget is, for a sentence: "the project", "Social", "Ada" or
/// "the label story:42".
pub async fn describe<C: GenericClient>(
    c: &C,
    project_id: &str,
    b: &Budget,
) -> Result<String, Error> {
    Ok(match b.scope.as_str() {
        "project" => "the project".to_string(),
        "group" => org::groups(c, project_id)
            .await?
            .into_iter()
            .find(|g| g.id == b.scope_id)
            .map(|g| g.input.name)
            .unwrap_or_else(|| "a group".into()),
        "member" => org::member(c, project_id, &b.scope_id).await?.place.name,
        _ => format!("the label {}", b.scope_id),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_plain_words() {
        assert!(label_ok("story:42"));
        assert!(label_ok("origin:chat"));
        assert!(label_ok("goal.q4-launch_2"));
        assert!(!label_ok(""));
        assert!(!label_ok("Story:42"), "upper case");
        assert!(!label_ok("story 42"), "a space");
        assert!(!label_ok(&"a".repeat(101)));
    }

    #[test]
    fn periods_start_in_utc() {
        let now = DateTime::parse_from_rfc3339("2026-10-24T15:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(
            period_start("day", now).to_rfc3339(),
            "2026-10-24T00:00:00+00:00"
        );
        // 2026-10-24 is a Saturday; its week began on Monday the 19th.
        assert_eq!(
            period_start("week", now).to_rfc3339(),
            "2026-10-19T00:00:00+00:00"
        );
        assert_eq!(
            period_start("month", now).to_rfc3339(),
            "2026-10-01T00:00:00+00:00"
        );
    }
}
