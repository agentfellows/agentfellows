//! Compute tiers: compute is chosen per task, not per agent. Each company
//! maps a tier, from T0 (a small local model) to T5 (a premium model with
//! extended thinking), to a model, the provider profile that serves it, and
//! the harness it runs best in. What caps the tier an agent may use is the
//! application's rule.
//!
//! The tiers live in the application's table `compute_tiers`, whose
//! definition is in the README.

use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};

/// The highest tier.
pub const MAX_TIER: i16 = 5;

/// The agent harnesses agent-workspace runs.
pub const HARNESSES: &[&str] = &["pi", "opencode", "claude-code", "kodelet", "goose", "talk"];

/// One tier's mapping.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Tier {
    #[serde(default)]
    pub tier: i16,
    pub model: String,
    pub profile_id: String,
    pub harness: String,
    /// Asks for extended thinking. Recorded, not yet passed on: Agent
    /// Workspace has no way to set a thinking budget.
    #[serde(default)]
    pub thinking: bool,
}

/// Reads and sets a company's tiers.
#[derive(Clone)]
pub struct Store {
    pool: Pool,
}

impl Store {
    pub fn new(pool: Pool) -> Store {
        Store { pool }
    }

    /// The tiers that have a model, lowest first.
    pub async fn list(&self, company_id: &str) -> Result<Vec<Tier>, Error> {
        let conn = self.pool.get().await?;
        list_in(&**conn, company_id).await
    }

    /// One tier, if it has a model.
    pub async fn get(&self, company_id: &str, tier: i16) -> Result<Option<Tier>, Error> {
        let conn = self.pool.get().await?;
        let row = conn
            .query_opt(
                "SELECT tier, model, profile_id::text, harness, thinking FROM compute_tiers
                 WHERE company_id::text = $1 AND tier = $2",
                &[&company_id, &tier],
            )
            .await?;
        Ok(row.as_ref().map(scan))
    }

    /// Sets what a tier runs on, or clears it with `None`, and records it.
    pub async fn set(
        &self,
        actor: &Actor,
        company_id: &str,
        tier: i16,
        to: Option<Tier>,
    ) -> Result<Option<Tier>, Error> {
        let mut conn = self.pool.get().await?;
        let tx = conn.transaction().await?;
        let to = set_in(&tx, actor, company_id, tier, to).await?;
        tx.commit().await?;
        Ok(to)
    }
}

/// The tiers that have a model, lowest first, read with any client.
pub async fn list_in<C: GenericClient>(c: &C, company_id: &str) -> Result<Vec<Tier>, Error> {
    let rows = c
        .query(
            "SELECT tier, model, profile_id::text, harness, thinking FROM compute_tiers
             WHERE company_id::text = $1 ORDER BY tier",
            &[&company_id],
        )
        .await?;
    Ok(rows.iter().map(scan).collect())
}

/// Sets a tier inside the caller's transaction; see [`Store::set`].
pub async fn set_in(
    tx: &Transaction<'_>,
    actor: &Actor,
    company_id: &str,
    tier: i16,
    to: Option<Tier>,
) -> Result<Option<Tier>, Error> {
    if !(0..=MAX_TIER).contains(&tier) {
        return Err(Error::Invalid(format!("a tier is T0 to T{MAX_TIER}")));
    }
    let to = match to {
        Some(mut t) => {
            t.tier = tier;
            t.model = t.model.trim().to_string();
            if t.model.is_empty() {
                return Err(Error::Invalid("a tier needs a model".into()));
            }
            if !HARNESSES.contains(&t.harness.as_str()) {
                return Err(Error::Invalid(format!(
                    "harness must be one of {}",
                    HARNESSES.join(", ")
                )));
            }
            Some(t)
        }
        None => None,
    };
    match &to {
        Some(t) => {
            let known = tx
                .query_opt(
                    "SELECT 1 FROM provider_profiles WHERE id::text = $1 AND company_id::text = $2",
                    &[&t.profile_id, &company_id],
                )
                .await?;
            if known.is_none() {
                return Err(Error::Invalid("unknown provider profile".into()));
            }
            tx.execute(
                    "INSERT INTO compute_tiers (company_id, tier, model, profile_id, harness, thinking)
                     VALUES ($1::text::uuid, $2, $3, $4::text::uuid, $5, $6)
                     ON CONFLICT (company_id, tier) DO UPDATE
                     SET model = $3, profile_id = $4::text::uuid, harness = $5, thinking = $6, updated_at = now()",
                    &[&company_id, &tier, &t.model, &t.profile_id, &t.harness, &t.thinking],
                )
                .await?;
        }
        None => {
            tx.execute(
                "DELETE FROM compute_tiers WHERE company_id::text = $1 AND tier = $2",
                &[&company_id, &tier],
            )
            .await?;
        }
    }
    audit::append(
        tx,
        company_id,
        Entry {
            actor: actor.clone(),
            action: "tier.set".into(),
            target_kind: "tier".into(),
            target_id: format!("T{tier}"),
            // Null when the tier was cleared.
            data: audit::data(&serde_json::json!({ "to": to })),
        },
    )
    .await?;
    Ok(to)
}

fn scan(row: &tokio_postgres::Row) -> Tier {
    Tier {
        tier: row.get(0),
        model: row.get(1),
        profile_id: row.get(2),
        harness: row.get(3),
        thinking: row.get(4),
    }
}
