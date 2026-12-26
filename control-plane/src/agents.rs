//! Agents' settings (RFC 0001, Agents). An agent is a member whose work is
//! runs; its settings are one record, versioned: each change is a new
//! revision, a run will record the revision it used, and any revision can
//! be restored as a new one.
//!
//! Settings are checked against what the project holds and the agent's
//! grade, never against a list written here: each tool must be in the
//! project's catalog, the model's profile or tier the project's, and the
//! grade's limits (tier, models, daily budget, tools) kept. Every problem
//! is listed at once.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::org::{self, Grade, Member};
use crate::tiers::HARNESSES;

/// The harnesses whose commands agent-workspace has checked by the gateway,
/// Claude Code by its hooks (agent-workspace's RFC 0027), OpenCode, Kodelet
/// and goose by a shell of agent-workspace's in place of their own (its RFC
/// 0028 and RFC 0030): an agent with `builtins: guarded` runs on one of them.
pub const GUARDED_HARNESSES: &[&str] = &["claude-code", "opencode", "kodelet", "goose"];

/// The levels of an agent's built-in tools (RFC 0066 section 1), from
/// least to most.
pub const LEVELS: &[&str] = &[NONE, FILES, GUARDED, SHELL];
pub const NONE: &str = "none";
pub const FILES: &str = "files";
pub const GUARDED: &str = "guarded";
pub const SHELL: &str = "shell";

/// The level an agent's runs on a harness have: its own, else `guarded`
/// on a harness that can be guarded and `shell` on any other (RFC 0066
/// step 5). A level a harness cannot take, as after its runs are moved
/// to pi, is `shell`, the only one pi has.
pub fn builtins<'a>(settings: &'a Settings, harness: &str) -> &'a str {
    if !GUARDED_HARNESSES.contains(&harness) {
        return SHELL;
    }
    settings.builtins.as_deref().unwrap_or(GUARDED)
}

/// Where an agent's subagents come from (RFC 0067): `server`, child runs
/// started by its tool `subagent_run`; `harness`, its harness's own
/// subagent tool; `off`, none.
pub const SUBAGENT_WAYS: &[&str] = &[SUBAGENTS_SERVER, SUBAGENTS_HARNESS, SUBAGENTS_OFF];
pub const SUBAGENTS_SERVER: &str = "server";
pub const SUBAGENTS_HARNESS: &str = "harness";
pub const SUBAGENTS_OFF: &str = "off";

/// The harnesses with a subagent tool of their own that agent-workspace
/// keeps to the agent's level: Claude Code's `Task`, OpenCode's `task`
/// and goose's `summon` (RFC 0067 section 7).
pub const HARNESS_SUBAGENTS: &[&str] = &["claude-code", "opencode", "goose"];

/// How many of a run's subagents may be going at once, when the agent
/// does not say (RFC 0067).
pub const MAX_SUBAGENTS: i32 = 3;

/// The most agents one agent may name as its helpers (RFC 0068).
pub const MAX_HELPERS: usize = 8;

/// The longest `about`, in characters (RFC 0068).
pub const ABOUT_MAX: usize = 200;

/// Where an agent's subagents come from: its own setting, else its
/// harness's own subagent tool when it has one, else none. The server's
/// subagents are a choice, for an agent whose pieces should each run in a
/// sandbox of their own (RFC 0067 step 4).
pub fn subagents(settings: &Settings) -> &str {
    match settings.subagents.as_deref() {
        Some(way) => way,
        None if HARNESS_SUBAGENTS.contains(&settings.harness.as_str()) => SUBAGENTS_HARNESS,
        None => SUBAGENTS_OFF,
    }
}

/// How hard a model may be asked to think, from the least to the most: the
/// words of the Messages API's `output_config.effort` (RFC 0030).
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// An agent's settings, as one revision keeps them.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// What the agent is for, and how it works.
    pub instructions: String,
    /// The provider profile and model it runs on, unless it runs on a tier.
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    /// The compute tier it runs on, which names a model and a profile.
    #[serde(default)]
    pub tier: Option<i16>,
    #[serde(default)]
    pub harness: String,
    /// What its harness's own tools may do (RFC 0026, RFC 0066): `none`,
    /// the project's tools only; `files`, also files in its workspace;
    /// `guarded`, also commands, each decided by the gateway before it
    /// runs; or `shell`, any command. None is the harness's default, see
    /// [`builtins`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builtins: Option<String>,
    /// How hard its model thinks: low, medium, high, xhigh or max, the
    /// Messages API's `output_config.effort` (RFC 0030). None leaves it to
    /// the harness. Sent to agent-workspace, whose gateway gives it only
    /// to a model that takes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// `off` keeps nothing between its runs (RFC 0034 step 3): no notes,
    /// no memory given, no episode written, no memory tools. None or `on`
    /// is the default. Its core notes are still given: a person wrote them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<String>,
    /// The daily pass's proposals made from nothing outside are carried
    /// out at once instead of waiting for a person (RFC 0034 step 4).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub memory_auto: bool,
    pub daily_budget_usd: f64,
    /// A run's time limit; 15 minutes when not given.
    #[serde(default)]
    pub run_minutes: i32,
    /// The most runs it may start in a UTC day; 0 follows the project's.
    #[serde(default)]
    pub runs_per_day: i32,
    /// The tools it may call; none given starts with its role's.
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    /// Tools it may call only with a person's approval, whatever the
    /// project allows (RFC 0013): an agent's policy only tightens.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ask_first: Vec<String>,
    /// The hosts it may reach from its sandbox.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// The skills it may load (RFC 0040): folders of the project's
    /// files under `Skills/`, by name, given to each of its runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    /// Where its subagents come from (RFC 0067): `server`, `harness` or
    /// `off`; none is decided by its harness, see [`subagents`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagents: Option<String>,
    /// How many of one run's subagents may be going at once, 1 to 10;
    /// none is [`MAX_SUBAGENTS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_subagents: Option<i32>,
    /// What it is for, in one line, for the agents that may hand it work
    /// and the people reading its page (RFC 0068). None, it cannot be a
    /// helper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// The agents of its project it may hand work to with `subagent_run`,
    /// by id, at most [`MAX_HELPERS`] (RFC 0068). Only with `subagents:
    /// server`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub helpers: Vec<String>,
    /// The minutes of quiet a sandbox is kept after one of its runs, 0 to
    /// 30, for the next run of the same thread (RFC 0069); none is
    /// [`WARM_MINUTES`], 0 keeps none. See [`warm`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warm: Option<i32>,
    /// Which threads `warm` applies to: `conversations`, `trees` or both;
    /// none is conversations alone. See [`warm_for`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warm_for: Option<Vec<String>>,
    /// The canvas catalog its runs show answers on with the tool `show`
    /// (RFC 0074), by its short name, such as `results/v2`. `on` is saved as
    /// the newest the server has; none, or `off`, is off. Saved with the
    /// revision, so a server that learns a newer catalog never changes the
    /// one an existing agent uses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<String>,
}

/// The minutes a sandbox is kept warm when an agent does not say
/// (RFC 0069).
pub const WARM_MINUTES: i32 = 5;

/// The most minutes a sandbox may be kept warm (RFC 0069).
pub const WARM_MAX: i32 = 30;

/// A conversation's runs: the runs of one agent with the same `thread:`
/// label (RFC 0014).
pub const WARM_CONVERSATIONS: &str = "conversations";

/// A tree's runs: a lead's runs on its lane, woken with its children's
/// answers (RFC 0041).
pub const WARM_TREES: &str = "trees";

/// The minutes an agent's sandboxes are kept warm.
pub fn warm(settings: &Settings) -> i32 {
    settings.warm.unwrap_or(WARM_MINUTES)
}

/// Whether an agent keeps its sandboxes warm for `threads`, one of
/// [`WARM_CONVERSATIONS`] and [`WARM_TREES`].
pub fn warm_for(settings: &Settings, threads: &str) -> bool {
    match &settings.warm_for {
        Some(list) => list.iter().any(|t| t == threads),
        None => threads == WARM_CONVERSATIONS,
    }
}

/// An agent: its member and its current settings.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Agent {
    pub member: Member,
    pub revision: i32,
    pub settings: Settings,
}

/// One revision, for an agent's history.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Revision {
    pub revision: i32,
    pub settings: Settings,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub created_by: Actor,
}

/// A host name an agent may reach, such as `github.com`, `*.example.com`
/// or `api.example.com:8443`; never an IP address.
fn host_ok(h: &str) -> bool {
    let h = h.strip_prefix("*.").unwrap_or(h);
    let (name, port) = match h.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (h, None),
    };
    if let Some(port) = port
        && (port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    let labels: Vec<&str> = name.split('.').collect();
    // The last label has a letter, so an address such as 127.0.0.1 is not
    // taken for a host name.
    let tld_ok = labels
        .last()
        .is_some_and(|l| l.bytes().any(|b| b.is_ascii_lowercase()));
    labels.len() >= 2
        && tld_ok
        && labels.iter().all(|l| {
            let b = l.as_bytes();
            !b.is_empty()
                && b.iter()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
                && b[0] != b'-'
                && b[b.len() - 1] != b'-'
        })
}

/// What is wrong with `helpers` on its own (RFC 0068): too many, one
/// named twice, the agent itself, or helpers without the server's
/// subagents, since a harness starts only copies of its own agent.
fn helper_problems(s: &Settings, agent_id: &str) -> Vec<String> {
    let mut problems = Vec::new();
    if s.helpers.is_empty() {
        return problems;
    }
    if s.helpers.len() > MAX_HELPERS {
        problems.push(format!("an agent has at most {MAX_HELPERS} helpers"));
    }
    let mut seen = std::collections::HashSet::new();
    if s.helpers.iter().any(|h| !seen.insert(h)) {
        problems.push("a helper is named once".into());
    }
    if s.helpers.iter().any(|h| h == agent_id) {
        problems.push(
            "an agent is not its own helper: leaving out `agent` hands work to itself".into(),
        );
    }
    if subagents(s) != SUBAGENTS_SERVER {
        problems.push("helpers need subagents: server".into());
    }
    problems
}

/// Checks that each of an agent's helpers is an agent of the project with
/// `about` set (RFC 0068). Asked when settings are saved, not at a run's
/// pre-flight: a helper changed since is refused when it is called, and
/// does not hold the agent's runs.
async fn check_helpers<C: GenericClient>(
    c: &C,
    project_id: &str,
    s: &Settings,
) -> Result<(), Error> {
    let mut problems = Vec::new();
    for id in &s.helpers {
        match get(c, project_id, id).await {
            Ok(helper) if helper.settings.about.is_none() => problems.push(format!(
                "{} has no about line, so it cannot be a helper",
                helper.member.place.name
            )),
            Ok(_) => {}
            Err(Error::NotFound(_) | Error::Invalid(_)) => {
                problems.push(format!("{id} is not an agent of this project"))
            }
            Err(e) => return Err(e),
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(Error::Invalid(problems.join("; ")))
    }
}

/// Fills defaults and lists every problem with settings, against the
/// project's records and the member's grade as they are now. Pre-flight
/// asks it again before a run, so a grade lowered since holds the run.
pub async fn check_settings<C: GenericClient>(
    c: &C,
    project_id: &str,
    member: &Member,
    s: &mut Settings,
) -> Result<(), Error> {
    let mut problems: Vec<String> = Vec::new();
    s.instructions = s.instructions.trim().to_string();
    if s.instructions.is_empty() || s.instructions.chars().count() > 20_000 {
        problems.push("instructions are 1 to 20,000 characters".into());
    }
    if s.harness.is_empty() {
        s.harness = "pi".into();
    }
    match s.builtins.as_deref() {
        None | Some(SHELL) => {}
        Some(level) if !LEVELS.contains(&level) => {
            problems.push(format!("built-in tools are one of {}", LEVELS.join(", ")))
        }
        // pi reaches the project's tools through its shell, and has no
        // hook for the gateway to decide its commands.
        Some(_) if !GUARDED_HARNESSES.contains(&s.harness.as_str()) => problems.push(format!(
            "built-in tools other than shell need the harness {}",
            GUARDED_HARNESSES.join(", ")
        )),
        Some(_) => {}
    }
    if !HARNESSES.contains(&s.harness.as_str()) {
        problems.push(format!("the harness is one of {}", HARNESSES.join(", ")));
    }
    if s.run_minutes == 0 {
        s.run_minutes = 15;
    }
    if let Some(e) = &s.effort
        && !EFFORTS.contains(&e.as_str())
    {
        problems.push(format!("the effort is one of {}", EFFORTS.join(", ")));
    }
    if let Some(m) = &s.memory
        && !["on", "off"].contains(&m.as_str())
    {
        problems.push("memory is on or off".to_string());
    }
    match s.subagents.as_deref() {
        None => {}
        Some(way) if !SUBAGENT_WAYS.contains(&way) => {
            problems.push(format!("subagents are one of {}", SUBAGENT_WAYS.join(", ")))
        }
        Some(SUBAGENTS_HARNESS) if !HARNESS_SUBAGENTS.contains(&s.harness.as_str()) => problems
            .push(format!(
                "a harness's own subagents need the harness {}",
                HARNESS_SUBAGENTS.join(", ")
            )),
        Some(_) => {}
    }
    if let Some(n) = s.max_subagents
        && !(1..=10).contains(&n)
    {
        problems.push("subagents at once are 1 to 10".into());
    }
    if let Some(n) = s.warm
        && !(0..=WARM_MAX).contains(&n)
    {
        problems.push(format!("warm is 0 to {WARM_MAX} minutes"));
    }
    if let Some(list) = &s.warm_for
        && let Some(t) = list
            .iter()
            .find(|t| ![WARM_CONVERSATIONS, WARM_TREES].contains(&t.as_str()))
    {
        problems.push(format!(
            "warm_for names {t:?}: it takes {WARM_CONVERSATIONS} and {WARM_TREES}"
        ));
    }
    match s.canvas.as_deref() {
        None => {}
        Some("off") => s.canvas = None,
        Some("on") => s.canvas = Some(crate::canvas::NEWEST.to_string()),
        Some(name) if crate::canvas::catalog_id(name).is_some() => {}
        Some(name) => {
            let known: Vec<&str> = crate::canvas::CATALOGS.iter().map(|(n, _)| *n).collect();
            problems.push(format!(
                "canvas names {name:?}: it takes on, off or a catalog this server has ({})",
                known.join(", ")
            ));
        }
    }
    // An empty line is no line.
    s.about = s
        .about
        .take()
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty());
    if s.about
        .as_ref()
        .is_some_and(|a| a.chars().count() > ABOUT_MAX)
    {
        problems.push(format!("about is at most {ABOUT_MAX} characters"));
    }
    problems.extend(helper_problems(s, &member.id));
    if !(1..=240).contains(&s.run_minutes) {
        problems.push("a run's time limit is 1 to 240 minutes".into());
    }
    if s.runs_per_day != 0 && !(1..=500).contains(&s.runs_per_day) {
        problems.push("runs a day are 1 to 500, or 0 to follow the project's".into());
    }
    if !(s.daily_budget_usd > 0.0 && s.daily_budget_usd <= 10_000.0) {
        problems.push("the daily budget is more than $0 and at most $10,000".into());
    }
    problems.extend(crate::skills::problems(&s.skills));
    for h in s.hosts.iter_mut() {
        *h = h.trim().to_lowercase();
        if !host_ok(h) {
            problems.push(format!(
                "{h:?} is not a host name such as github.com or *.example.com"
            ));
        }
    }

    // The model: a profile and a model of the project's, or a tier the
    // project has set, never both.
    let model: Option<String> = match (&s.tier, &s.profile_id) {
        (Some(_), Some(_)) => {
            problems.push("an agent runs on a tier or on a profile and model, not both".into());
            None
        }
        (Some(t), None) => {
            let row = c
                .query_opt(
                    "SELECT model FROM agent_runtime.compute_tiers WHERE company_id = $1::text::uuid AND tier = $2",
                    &[&project_id, t],
                )
                .await?;
            match row {
                Some(r) => Some(r.get(0)),
                None => {
                    problems.push(format!("the project has no model for T{t}"));
                    None
                }
            }
        }
        (None, Some(p)) => {
            let known = c
                .query_opt(
                    "SELECT 1 FROM agent_runtime.provider_profiles
                     WHERE company_id = $1::text::uuid AND id::text = $2",
                    &[&project_id, p],
                )
                .await?;
            if known.is_none() {
                problems.push("the provider profile is not the project's".into());
            }
            match s.model.as_deref().map(str::trim) {
                Some(m) if !m.is_empty() && !m.contains([' ', ',']) => Some(m.to_string()),
                _ => {
                    problems.push(
                        "a model id is needed with a profile, without spaces or commas".into(),
                    );
                    None
                }
            }
        }
        (None, None) => {
            problems.push("an agent runs on a tier, or on a provider profile and a model".into());
            None
        }
    };

    // Tools: from the role when none are given, then each in the catalog.
    if s.tools.is_none() {
        let from_role = match &member.place.role_id {
            Some(role_id) => org::roles(c, project_id)
                .await?
                .into_iter()
                .find(|r| &r.id == role_id)
                .map(|r| r.input.tools)
                .unwrap_or_default(),
            None => Vec::new(),
        };
        s.tools = Some(from_role);
    }
    let tools = s.tools.clone().unwrap_or_default();
    if !tools.is_empty() {
        let rows = c
            .query(
                "SELECT name FROM agent_runtime.tools WHERE project_id = $1::text::uuid AND name = ANY($2)",
                &[&project_id, &tools],
            )
            .await?;
        let known: Vec<String> = rows.iter().map(|r| r.get(0)).collect();
        for t in &tools {
            if !known.contains(t) {
                problems.push(format!("{t} is not in the project's tool catalog"));
            }
        }
    }

    // The grade's limits.
    if let Some(grade_id) = &member.place.grade_id {
        let grade: Grade = org::grade(c, project_id, grade_id).await?;
        let g = &grade.input;
        if let (Some(t), Some(max)) = (s.tier, g.max_tier)
            && t > max
        {
            problems.push(format!("{} may use tiers up to T{max}, not T{t}", g.name));
        }
        if let Some(m) = &model
            && !grade.allows_model(m)
        {
            problems.push(format!("{} may not use the model {m}", g.name));
        }
        if let Some(max) = g.daily_budget_max
            && s.daily_budget_usd > max
        {
            problems.push(format!("{} may hold at most ${max} a day", g.name));
        }
        for t in &tools {
            if !grade.allows_tool(t) {
                problems.push(format!("{} may not be given {t}", g.name));
            }
        }
    }

    if problems.is_empty() {
        Ok(())
    } else {
        Err(Error::Invalid(problems.join("; ")))
    }
}

/// The agent member `id` of the project, refusing a person.
pub async fn agent_member<C: GenericClient>(
    c: &C,
    project_id: &str,
    id: &str,
) -> Result<Member, Error> {
    let member = org::member(c, project_id, id).await?;
    if member.kind != "agent" {
        return Err(Error::Invalid(format!(
            "{} is a person, not an agent",
            member.place.name
        )));
    }
    Ok(member)
}

/// Checks settings and keeps them as the agent's next revision, recorded
/// as `agent.revised`.
pub async fn revise(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    member_id: &str,
    mut settings: Settings,
) -> Result<Agent, Error> {
    let member = agent_member(tx, project_id, member_id).await?;
    // The member's row, locked, keeps two revisions from taking one number.
    tx.execute(
        "SELECT 1 FROM agent_runtime.members WHERE id::text = $1 FOR UPDATE",
        &[&member_id],
    )
    .await?;
    check_settings(tx, project_id, &member, &mut settings).await?;
    check_helpers(tx, project_id, &settings).await?;
    let stored = serde_json::to_value(&settings).map_err(|e| Error::Invalid(e.to_string()))?;
    let row = tx
        .query_one(
            "INSERT INTO agent_runtime.agent_revisions (member_id, revision, settings, created_by_kind, created_by_id)
             VALUES ($1::text::uuid,
                     (SELECT coalesce(max(revision), 0) + 1 FROM agent_runtime.agent_revisions
                      WHERE member_id = $1::text::uuid),
                     $2, $3, $4)
             RETURNING revision",
            &[&member_id, &stored, &actor.kind, &actor.id],
        )
        .await?;
    let revision: i32 = row.get(0);
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "agent.revised".into(),
            target_kind: "agent".into(),
            target_id: member_id.into(),
            data: audit::data(&serde_json::json!({ "revision": revision, "settings": settings })),
        },
    )
    .await?;
    Ok(Agent {
        member,
        revision,
        settings,
    })
}

/// Restores an earlier revision as the next one, checked again against
/// the project and grade as they are now.
pub async fn restore(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    member_id: &str,
    revision: i32,
) -> Result<Agent, Error> {
    let old = revisions(tx, project_id, member_id)
        .await?
        .into_iter()
        .find(|r| r.revision == revision)
        .ok_or_else(|| Error::NotFound(format!("revision {revision}")))?;
    revise(tx, actor, project_id, member_id, old.settings).await
}

/// An agent with its current settings; an agent never revised has none.
pub async fn get<C: GenericClient>(
    c: &C,
    project_id: &str,
    member_id: &str,
) -> Result<Agent, Error> {
    let member = agent_member(c, project_id, member_id).await?;
    let current = revisions(c, project_id, member_id)
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| Error::NotFound(format!("settings for {}", member.place.name)))?;
    Ok(Agent {
        member,
        revision: current.revision,
        settings: current.settings,
    })
}

/// An agent's revisions, newest first.
pub async fn revisions<C: GenericClient>(
    c: &C,
    project_id: &str,
    member_id: &str,
) -> Result<Vec<Revision>, Error> {
    agent_member(c, project_id, member_id).await?;
    let rows = c
        .query(
            "SELECT revision, settings, created_at, created_by_kind, created_by_id
             FROM agent_runtime.agent_revisions WHERE member_id::text = $1 ORDER BY revision DESC",
            &[&member_id],
        )
        .await?;
    rows.iter()
        .map(|r| {
            Ok(Revision {
                revision: r.get(0),
                settings: serde_json::from_value(r.get(1))
                    .map_err(|e| Error::Invalid(format!("stored settings: {e}")))?,
                created_at: r.get(2),
                created_by: Actor {
                    kind: r.get(3),
                    id: r.get(4),
                },
            })
        })
        .collect()
}

/// A tool in the project's catalog.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    /// `connector`, `webhook` or `library`.
    pub kind: String,
    #[serde(default)]
    pub description: String,
    /// Reaches outside the project; never given unless named.
    #[serde(default)]
    pub outside: bool,
    /// The JSON Schema of its arguments, an object's; none given takes
    /// any object.
    #[serde(default)]
    pub input_schema: Value,
    /// A webhook tool's address, which the gateway calls signed; only a
    /// webhook tool has one.
    #[serde(default)]
    pub url: String,
    /// A call waits as a proposal until a person approves it.
    #[serde(default)]
    pub needs_approval: bool,
    /// It sends something out of the project, as posting or emailing does
    /// (RFC 0050): a run that read outside content may not call it unasked. The
    /// application says so for its webhook tools; a connector action
    /// sends when it can write.
    #[serde(default)]
    pub sends: bool,
    /// How long a proposal of it waits before it expires; 48 when not
    /// given.
    #[serde(default)]
    pub approval_hours: i32,
    /// How its proposals are decided (RFC 0011). Only
    /// [`set_decide_with`] changes it: a tool is added deciding with a
    /// passkey, and replacing it keeps what it was, so an application
    /// putting its catalog on the server never undoes a person's choice.
    #[serde(default)]
    pub decide_with: DecideWith,
}

/// How a tool's proposals are decided (RFC 0011).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DecideWith {
    /// The person's passkey signs each decision in its own ceremony.
    #[default]
    Passkey,
    /// Any of the person's sessions decides, a device's included.
    Session,
}

impl DecideWith {
    pub fn as_str(self) -> &'static str {
        match self {
            DecideWith::Passkey => "passkey",
            DecideWith::Session => "session",
        }
    }

    pub fn parse(s: &str) -> Result<DecideWith, Error> {
        match s {
            "passkey" => Ok(DecideWith::Passkey),
            "session" => Ok(DecideWith::Session),
            _ => Err(Error::Invalid("decide_with is passkey or session".into())),
        }
    }
}

/// Adds a tool to the project's catalog, recorded as `tool.added`. A
/// connector tool is named by its action, and takes its description,
/// schema and `outside` from the connector's manifest.
pub async fn add_tool(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    t: Tool,
) -> Result<Tool, Error> {
    let action = connector_action(tx, project_id, &t).await?;
    let t = Tool {
        decide_with: DecideWith::Passkey,
        ..checked(t, action)?
    };
    crate::keys::project(tx, project_id).await?;
    let taken = tx
        .query_opt(
            "SELECT 1 FROM agent_runtime.tools WHERE project_id = $1::text::uuid AND name = $2",
            &[&project_id, &t.name],
        )
        .await?;
    if taken.is_some() {
        return Err(Error::Exists(format!("a tool {}", t.name)));
    }
    tx.execute(
        "INSERT INTO agent_runtime.tools (project_id, name, kind, description, outside, input_schema, url,
             needs_approval, approval_hours, sends)
         VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        &[
            &project_id,
            &t.name,
            &t.kind,
            &t.description,
            &t.outside,
            &t.input_schema,
            &t.url,
            &t.needs_approval,
            &t.approval_hours,
            &t.sends,
        ],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "tool.added".into(),
            target_kind: "tool".into(),
            target_id: t.name.clone(),
            data: audit::data(&t),
        },
    )
    .await?;
    Ok(t)
}

/// For a connector tool, the connection's action it names and its
/// description: the manifest's, and for a connection not named as its
/// connector, saying which one, so an agent given two accounts' tools can
/// tell them apart.
async fn connector_action(
    tx: &Transaction<'_>,
    project_id: &str,
    t: &Tool,
) -> Result<Option<crate::connectors::Described>, Error> {
    if t.kind != "connector" {
        return Ok(None);
    }
    crate::connectors::described(tx, project_id, &t.name).await
}

/// A tool as the catalog keeps it, checked: its name and kind, a connector
/// action's and a library tool's description and schema taken from the
/// server, a webhook's address, and how long a proposal waits.
/// Whether a connection's action sends something out: one that can
/// write or destroy acts on the outside service, one that reads does not
/// (RFC 0050).
pub fn sends_by_level(level: crate::connectors::Level) -> bool {
    level != crate::connectors::Level::Read
}

fn checked(mut t: Tool, connector: Option<crate::connectors::Described>) -> Result<Tool, Error> {
    let name_ok = t.name.len() <= 64
        && t.name.starts_with(|c: char| c.is_ascii_lowercase())
        && t.name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.');
    if !name_ok {
        return Err(Error::Invalid(
            "a tool's name is lower-case letters, digits, _ and ., starting with a letter".into(),
        ));
    }
    if !["connector", "webhook", "library"].contains(&t.kind.as_str()) {
        return Err(Error::Invalid(
            "a tool is a connector, webhook or library tool".into(),
        ));
    }
    if t.kind == "connector" {
        let Some(a) = connector else {
            return Err(Error::Invalid(format!(
                "{} is not a connector action; GET /v1/connections lists them",
                t.name
            )));
        };
        // The manifest, or the MCP server, says what the action is. The
        // project may make it need approval, never the opposite.
        t.description = a.description;
        t.input_schema = a.input_schema;
        t.outside = a.outside;
        t.sends = sends_by_level(a.level);
        t.needs_approval = t.needs_approval || a.needs_approval;
    }
    // One of the server's own tools: its description and schema are the
    // server's.
    if t.kind == "library"
        && let Some(own) = crate::library::find(&t.name)
    {
        t.description = own.description.to_string();
        t.input_schema = own.input_schema;
        t.needs_approval = t.needs_approval || crate::library::always_waits(&t.name);
    }
    if t.input_schema.is_null() {
        t.input_schema = json!({ "type": "object" });
    }
    if t.input_schema["type"] != "object" {
        return Err(Error::Invalid(
            "a tool's input_schema is a JSON Schema of type object".into(),
        ));
    }
    let web = t.url.starts_with("https://") || t.url.starts_with("http://");
    match t.kind.as_str() {
        "webhook" if !web => {
            return Err(Error::Invalid(
                "a webhook tool needs the url the gateway calls, http:// or https://".into(),
            ));
        }
        "webhook" => {}
        _ if !t.url.is_empty() => {
            return Err(Error::Invalid("only a webhook tool has a url".into()));
        }
        _ => {}
    }
    if t.approval_hours == 0 {
        t.approval_hours = 48;
    }
    if !(1..=720).contains(&t.approval_hours) {
        return Err(Error::Invalid(
            "a proposal waits between 1 and 720 hours".into(),
        ));
    }
    Ok(t)
}

/// Takes a tool out of the project's catalog (RFC 0013's Off): no agent
/// given it can call it until it is added again. The agents' settings keep
/// its name, so adding it again gives it back to them.
pub async fn remove_tool(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
) -> Result<(), Error> {
    let removed = tx
        .execute(
            "DELETE FROM agent_runtime.tools WHERE project_id = $1::text::uuid AND name = $2",
            &[&project_id, &name],
        )
        .await?;
    if removed == 0 {
        return Err(Error::NotFound(format!("a tool {name}")));
    }
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "tool.removed".into(),
            target_kind: "tool".into(),
            target_id: name.into(),
            data: audit::data(&json!({})),
        },
    )
    .await?;
    Ok(())
}

/// Replaces a tool of the catalog, as [`add_tool`] checks it: its
/// description, schema, address and approval change, its name and kind
/// never. Recorded as `tool.changed`. Agents given it keep it.
pub async fn replace_tool(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
    t: Tool,
) -> Result<Tool, Error> {
    if t.name != name {
        return Err(Error::Invalid(format!(
            "a tool keeps its name: this is {name}"
        )));
    }
    let action = connector_action(tx, project_id, &t).await?;
    let mut t = checked(t, action)?;
    let stored = tx
        .query_opt(
            "SELECT kind, decide_with FROM agent_runtime.tools
             WHERE project_id = $1::text::uuid AND name = $2 FOR UPDATE",
            &[&project_id, &name],
        )
        .await?;
    let Some(stored) = stored else {
        return Err(Error::NotFound(format!("a tool {name}")));
    };
    let kind: String = stored.get(0);
    if kind != t.kind {
        return Err(Error::Invalid(format!(
            "{name} is a {kind} tool and stays one"
        )));
    }
    t.decide_with = DecideWith::parse(stored.get(1))?;
    tx.execute(
        "UPDATE agent_runtime.tools SET description = $3, outside = $4, input_schema = $5, url = $6,
             needs_approval = $7, approval_hours = $8, sends = $9
         WHERE project_id = $1::text::uuid AND name = $2",
        &[
            &project_id,
            &t.name,
            &t.description,
            &t.outside,
            &t.input_schema,
            &t.url,
            &t.needs_approval,
            &t.approval_hours,
            &t.sends,
        ],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "tool.changed".into(),
            target_kind: "tool".into(),
            target_id: t.name.clone(),
            data: audit::data(&t),
        },
    )
    .await?;
    Ok(t)
}

/// The project's tool catalog, by name.
pub async fn tools<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Tool>, Error> {
    let rows = c
        .query(
            "SELECT name, kind, description, outside, input_schema, url, needs_approval, approval_hours,
                 decide_with, sends
             FROM agent_runtime.tools
             WHERE project_id = $1::text::uuid ORDER BY name",
            &[&project_id],
        )
        .await?;
    rows.iter()
        .map(|r| {
            Ok(Tool {
                name: r.get(0),
                kind: r.get(1),
                description: r.get(2),
                outside: r.get(3),
                input_schema: r.get(4),
                url: r.get(5),
                needs_approval: r.get(6),
                approval_hours: r.get(7),
                decide_with: DecideWith::parse(r.get(8))?,
                sends: r.get(9),
            })
        })
        .collect()
}

/// How the proposals of the project's tool `name` are decided, read in
/// `c`'s transaction with the row locked against a change until it ends.
/// A tool since removed from the catalog decides with a passkey. A change
/// to notes (RFC 0034) decides with a person's session: that session may
/// write the same notes itself, so a passkey would guard nothing more.
pub async fn decide_with<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<DecideWith, Error> {
    if crate::library::changes_notes(name) {
        return Ok(DecideWith::Session);
    }
    let row = c
        .query_opt(
            "SELECT decide_with FROM agent_runtime.tools
             WHERE project_id = $1::text::uuid AND name = $2 FOR SHARE",
            &[&project_id, &name],
        )
        .await?;
    match row {
        Some(r) => DecideWith::parse(r.get(0)),
        None => Ok(DecideWith::Passkey),
    }
}

/// Sets how the tool `name`'s proposals are decided, recorded as
/// `tool.decide_with_set` with the old value and the new. The caller has
/// made sure lowering it to [`DecideWith::Session`] was signed by the
/// person's passkey; raising it to a passkey is always allowed.
pub async fn set_decide_with(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
    to: DecideWith,
) -> Result<Tool, Error> {
    let from = tx
        .query_opt(
            "SELECT decide_with FROM agent_runtime.tools
             WHERE project_id = $1::text::uuid AND name = $2 FOR UPDATE",
            &[&project_id, &name],
        )
        .await?
        .ok_or_else(|| Error::NotFound(format!("a tool {name}")))?;
    let from = DecideWith::parse(from.get(0))?;
    if from != to {
        tx.execute(
            "UPDATE agent_runtime.tools SET decide_with = $3
             WHERE project_id = $1::text::uuid AND name = $2",
            &[&project_id, &name, &to.as_str()],
        )
        .await?;
        audit::append(
            tx,
            project_id,
            Entry {
                actor: actor.clone(),
                action: "tool.decide_with_set".into(),
                target_kind: "tool".into(),
                target_id: name.to_string(),
                data: audit::data(&json!({ "tool": name, "from": from, "to": to })),
            },
        )
        .await?;
    }
    tools(tx, project_id)
        .await?
        .into_iter()
        .find(|t| t.name == name)
        .ok_or_else(|| Error::NotFound(format!("a tool {name}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subagents_are_the_harnesses_own_unless_chosen() {
        let on = |harness: &str, way: Option<&str>| Settings {
            harness: harness.into(),
            subagents: way.map(String::from),
            ..Settings::default()
        };
        assert_eq!(subagents(&on("goose", None)), SUBAGENTS_HARNESS);
        assert_eq!(subagents(&on("claude-code", None)), SUBAGENTS_HARNESS);
        // pi has no subagent tool of its own.
        assert_eq!(subagents(&on("pi", None)), SUBAGENTS_OFF);
        assert_eq!(subagents(&on("pi", Some("server"))), SUBAGENTS_SERVER);
        assert_eq!(subagents(&on("opencode", Some("off"))), SUBAGENTS_OFF);
    }

    #[test]
    fn helpers_are_checked_on_their_own() {
        let with = |helpers: &[&str], way: &str| Settings {
            harness: "goose".into(),
            subagents: Some(way.into()),
            helpers: helpers.iter().map(|h| h.to_string()).collect(),
            ..Settings::default()
        };
        assert!(helper_problems(&with(&[], "harness"), "me").is_empty());
        assert!(helper_problems(&with(&["a", "b"], "server"), "me").is_empty());
        let problems = |s: Settings| helper_problems(&s, "me").join("; ");
        assert!(problems(with(&["a"], "harness")).contains("need subagents: server"));
        assert!(problems(with(&["a", "a"], "server")).contains("named once"));
        assert!(problems(with(&["me"], "server")).contains("not its own helper"));
        let nine: Vec<String> = (0..9).map(|i| i.to_string()).collect();
        let nine: Vec<&str> = nine.iter().map(String::as_str).collect();
        assert!(problems(with(&nine, "server")).contains("at most 8 helpers"));
    }
}
