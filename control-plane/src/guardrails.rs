//! A run's tool calls, kept as the history agent-guard checks each new
//! call against: those that ran, with what they returned, and those the
//! guardrails refused, so a loop can be counted. The policy itself is the
//! application's (agent-guard's `Policy`).
//!
//! The calls live in the application's table `tool_calls`, whose definition
//! is in the README.

use agent_guard::Call;
use serde_json::Value;
use tokio_postgres::GenericClient;

use crate::Error;

/// A run's calls so far, oldest first, as agent-guard reads them: those
/// that ran, and those the guardrails refused.
pub async fn history<C: GenericClient>(db: &C, run_id: &str) -> Result<Vec<Call>, Error> {
    let rows = db
        .query(
            "SELECT tool, arguments, result, refused_by FROM tool_calls WHERE run_id::text = $1 ORDER BY created_at, id",
            &[&run_id],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| Call {
            tool: r.get(0),
            arguments: r.get(1),
            result: r.get(2),
            refused_by: r.get(3),
        })
        .collect())
}

/// Adds a call to its run's history: one that ran, with what it returned,
/// or one that `refused_by` refused, so a loop can be counted.
pub async fn remember<C: GenericClient>(
    db: &C,
    company_id: &str,
    run_id: &str,
    tool: &str,
    arguments: &Value,
    result: Option<&Value>,
    refused_by: Option<&str>,
) -> Result<(), Error> {
    db.execute(
        "INSERT INTO tool_calls (company_id, run_id, tool, arguments, result, refused_by)
         VALUES ($1::text::uuid, $2::text::uuid, $3, $4, $5, $6)",
        &[&company_id, &run_id, &tool, arguments, &result, &refused_by],
    )
    .await?;
    Ok(())
}
