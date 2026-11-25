//! The daily pass over an agent's memory (RFC 0034 step 4): once a day,
//! for each agent with memory on that worked since its last pass and is not
//! working now, a run of that agent on the project's cheapest tier looks
//! back over what happened and proposes changes to its notes, its core
//! notes and the project's notes. It never makes them: each is a proposal
//! a person decides, unless the agent's `memory_auto` lets one made from
//! nothing outside be carried out at once. It counts in the agent's budget
//! like any run.

use agent_lore::{Filter, Kind, Lore, PgStore, Trust};
use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde_json::json;
use tokio_postgres::GenericClient;

use crate::Error;
use crate::agents::Tool;
use crate::audit::Actor;
use crate::runs::{self, Run};

/// The label of a pass's run.
pub const LABEL: &str = "memory-pass";

/// How long after a pass the next may be.
pub const EVERY_HOURS: f64 = 24.0;

/// The most episodes a pass is shown.
const MAX_EPISODES: usize = 60;

/// Whether `run` is a daily pass.
pub fn is_pass(run: &Run) -> bool {
    run.labels.iter().any(|l| l == LABEL)
}

/// Who asks for a pass: the server, never a person.
fn passer() -> Actor {
    Actor {
        kind: "system".into(),
        id: "memory-pass".into(),
    }
}

/// The tools a pass is given, whatever the agent's own: it reads its
/// notes and proposes. What it proposes waits for a person unless `auto`;
/// a change to the project's notes always waits, and anything after an
/// outside read waits (the gateway's rules for these tools).
pub fn tools(auto: bool) -> Vec<Tool> {
    [
        "knowledge_read",
        "note_save",
        "note_forget",
        "core_notes_set",
        "project_notes_set",
    ]
    .into_iter()
    .filter_map(crate::library::find)
    .map(|t| Tool {
        name: t.name.into(),
        kind: "library".into(),
        description: t.description.into(),
        outside: false,
        input_schema: t.input_schema,
        url: String::new(),
        // Its tools act on the server alone, never outside.
        sends: false,
        needs_approval: t.name != "knowledge_read"
            && (!auto || crate::library::always_waits(t.name)),
        approval_hours: 72,
        decide_with: Default::default(),
    })
    .collect()
}

/// Asks for every pass that is due; answers how many were asked for, and
/// why any could not be, each tried again at the next look.
pub async fn ask_all(pool: &Pool) -> Result<(usize, Vec<String>), Error> {
    let due: Vec<(String, String, Option<DateTime<Utc>>)> = {
        let conn = pool.get().await?;
        conn.query(
            "SELECT m.project_id::text, m.id::text, p.last_at
             FROM agent_runtime.members m
             JOIN LATERAL (SELECT r.settings FROM agent_runtime.agent_revisions r
                           WHERE r.member_id = m.id ORDER BY r.revision DESC LIMIT 1) s ON true
             LEFT JOIN agent_runtime.memory_passes p
               ON p.project_id = m.project_id AND p.member_id = m.id
             WHERE m.kind = 'agent' AND m.status = 'active'
               AND coalesce(s.settings->>'memory', 'on') <> 'off'
               AND (p.last_at IS NULL OR p.last_at < now() - make_interval(hours => $1))
               AND EXISTS (SELECT 1 FROM agent_runtime.runs r
                           WHERE r.member_id = m.id AND r.status = 'ended'
                             AND r.created_at > coalesce(p.last_at, '-infinity'::timestamptz)
                             AND NOT ($2 = ANY(r.labels)) AND NOT ($3 = ANY(r.labels))
                             AND NOT EXISTS (SELECT 1 FROM unnest(r.labels) l
                                             WHERE l LIKE 'summary:%' OR l LIKE 'save:%'
                                                OR l LIKE 'room-summary:%'))
               AND NOT EXISTS (SELECT 1 FROM agent_runtime.runs r
                               WHERE r.member_id = m.id AND r.status <> 'ended')",
            &[&(EVERY_HOURS as i32), &LABEL, &crate::memory::PRIVATE_LABEL],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .collect()
    };
    let (mut asked, mut failed) = (0, Vec::new());
    for (project_id, agent_id, last_at) in due {
        match ask(pool, &project_id, &agent_id, last_at).await {
            Ok(()) => asked += 1,
            Err(e) => failed.push(format!("agent {agent_id}: {e}")),
        }
    }
    Ok((asked, failed))
}

/// Asks for one agent's pass, given what happened since `last_at`, and
/// records it as done, whether the run was held or not: a refused pass
/// waits for the next day rather than asking again each look.
async fn ask(
    pool: &Pool,
    project_id: &str,
    agent_id: &str,
    last_at: Option<DateTime<Utc>>,
) -> Result<(), Error> {
    let lore = Lore::new(PgStore::new(pool.clone()));
    let scope = crate::memory::agent_scope(agent_id)?;
    let mut episodes = lore
        .list(
            std::slice::from_ref(&scope),
            &Filter {
                kinds: vec![Kind::Episode],
                limit: MAX_EPISODES,
                ..Filter::default()
            },
        )
        .await
        .map_err(crate::memory::lore_error)?;
    episodes.retain(|e| last_at.is_none_or(|t| DateTime::<Utc>::from(e.created_at) > t));
    episodes.reverse();
    let mut conn = pool.get().await?;
    let summaries: Vec<(String, bool)> = conn
        .query(
            "SELECT text, outside FROM agent_runtime.conversation_summaries
             WHERE project_id::text = $1 AND member_id::text = $2 AND text <> ''
               AND updated_at > coalesce($3, '-infinity'::timestamptz)
             ORDER BY updated_at",
            &[&project_id, &agent_id, &last_at],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get::<_, Option<bool>>(1).unwrap_or(false)))
        .collect();
    let outside =
        episodes.iter().any(|e| e.trust == Trust::Untrusted) || summaries.iter().any(|(_, o)| *o);
    let lines: Vec<String> = episodes
        .iter()
        .map(|e| {
            let when: DateTime<Utc> = e.created_at.into();
            format!("- ({}) {}", when.format("%Y-%m-%d"), e.text)
        })
        .collect();
    let task = task_text(
        &lines,
        &summaries.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>(),
    );
    let tx = conn.transaction().await?;
    let limits = runs::Limits {
        tier: cheapest_tier(&*tx, project_id).await?,
        ..Default::default()
    };
    let asked = Box::pin(runs::request(
        &tx,
        &passer(),
        project_id,
        agent_id,
        &task,
        &[LABEL.to_string()],
        &limits,
        &[],
        None,
    ))
    .await?;
    crate::wakes::queue(&tx, &asked, None, None).await?;
    // What came from outside makes every proposal of the pass wait.
    if outside {
        tx.execute(
            "UPDATE agent_runtime.runs SET memory_untrusted = true WHERE id::text = $1",
            &[&asked.id],
        )
        .await?;
    }
    tx.execute(
        "INSERT INTO agent_runtime.memory_passes (project_id, member_id, last_at, run_id)
         VALUES ($1::text::uuid, $2::text::uuid, now(), $3::text::uuid)
         ON CONFLICT (project_id, member_id) DO UPDATE
             SET last_at = now(), run_id = EXCLUDED.run_id",
        &[&project_id, &agent_id, &asked.id],
    )
    .await?;
    crate::audit::append(
        &tx,
        project_id,
        crate::audit::Entry {
            actor: passer(),
            action: "memory.pass_asked".into(),
            target_kind: "run".into(),
            target_id: asked.id.clone(),
            data: crate::audit::data(&json!({
                "agent": agent_id,
                "episodes": episodes.len(),
                "summaries": summaries.len(),
                "outside": outside,
            })),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// A pass's task: what to do, then what happened since the last one.
pub fn task_text(episodes: &[String], summaries: &[String]) -> String {
    let mut out = String::from(
        "Once a day you look back over your recent work to keep your memory useful. Below is what \
         happened since you last looked. Propose a change only where it will help next time: keep \
         or correct a note with note_save (read it with knowledge_read first and write the whole \
         note), put a note that is wrong or no longer useful aside with note_forget, change your \
         core notes with core_notes_set, or what every agent knows about the people you work for \
         with project_notes_set. Say why in each. A person decides each. At most five changes; \
         none at all is a fine answer when nothing is worth keeping. When two notes disagree, keep \
         the newer with its date and say so.\n",
    );
    if !summaries.is_empty() {
        out.push_str("\n## Conversations, in your own summaries\n");
        for s in summaries {
            out.push_str(&format!("{}\n", s.trim()));
        }
    }
    out.push_str("\n## What you did\n");
    if episodes.is_empty() {
        out.push_str("- Nothing kept as an episode.\n");
    }
    for e in episodes {
        out.push_str(e);
        out.push('\n');
    }
    // Within a run's task limit, the newest kept.
    let chars: Vec<char> = out.chars().collect();
    if chars.len() > 19_000 {
        return chars[chars.len() - 19_000..].iter().collect();
    }
    out
}

/// The project's cheapest compute tier; none uses the agent's own model.
async fn cheapest_tier<C: GenericClient>(c: &C, project_id: &str) -> Result<Option<i16>, Error> {
    Ok(c.query_one(
        "SELECT min(tier) FROM agent_runtime.compute_tiers WHERE company_id::text = $1",
        &[&project_id],
    )
    .await?
    .get(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_is_told_what_happened_and_may_only_propose() {
        let task = task_text(
            &["- (2026-11-17) Task: Draft a post. Outcome: done.".into()],
            &["Rosa asked for shorter posts.".into()],
        );
        assert!(task.starts_with("Once a day you look back"));
        assert!(task.contains("## Conversations, in your own summaries\nRosa asked"));
        assert!(task.contains("## What you did\n- (2026-11-17) Task: Draft a post."));
        let names: Vec<String> = tools(false).into_iter().map(|t| t.name).collect();
        assert_eq!(
            names,
            [
                "knowledge_read",
                "note_save",
                "note_forget",
                "core_notes_set",
                "project_notes_set"
            ]
        );
        assert!(
            tools(false)
                .iter()
                .filter(|t| t.name != "knowledge_read")
                .all(|t| t.needs_approval)
        );
        let auto = tools(true);
        assert!(
            !auto
                .iter()
                .find(|t| t.name == "note_save")
                .unwrap()
                .needs_approval
        );
        assert!(
            auto.iter()
                .find(|t| t.name == "project_notes_set")
                .unwrap()
                .needs_approval
        );
    }
}
