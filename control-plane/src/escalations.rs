//! Escalations (RFC 0004): stuck work, one escalation per stuck thing,
//! raised in the transaction that noticed it. A policy, data the project
//! sets, says who hears of it step by step: an agent, woken to act on it
//! (`wakes`), or a person, told on their feed (`notices`), each step with
//! a time to act before the next. It ends when the work moves, a target
//! answers, or a person marks it seen, and its notices are cleared with it.
//!
//! The server raises three kinds itself: an agent's runs ending in error
//! as many times in a row as the project's limit (`errors`), a guardrail
//! stopping a run (`breaker`), and a proposal waiting past the project's
//! limit (`proposal`). An application raises its own through the API.
//!
//! A step whose target cannot act is passed over, with why on record: no
//! such member, the agent whose work is stuck, an agent for a proposal
//! (only a person decides one), or an agent whose run would be held.

use chrono::{DateTime, Duration, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::{GenericClient, Transaction};

use agent_herald::{Notice, Severity};

use crate::Error;
use crate::agents;
use crate::audit::{self, Actor, Entry};
use crate::notices;
use crate::org;
use crate::runs::{self, Run};
use crate::wakes::{self, NewWake};

/// The kinds the server raises.
pub const ERRORS: &str = "errors";
pub const BREAKER: &str = "breaker";
pub const PROPOSAL: &str = "approval";

/// Who raises, steps and ends escalations the server notices itself.
pub fn actor() -> Actor {
    Actor {
        kind: "system".into(),
        id: "escalation".into(),
    }
}

// Policies, held as data.

/// Who a step tells. On the wire, `{"kind": "group_lead"}` and the like.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    /// One member, an agent or a person.
    Member { member_id: String },
    /// The lead of the group whose work it is.
    GroupLead,
    /// The member the group's lead answers to.
    LeadManager,
    /// The member the stuck member answers to (RFC 0033), whatever group
    /// either is in.
    Manager,
    /// The people among the members of a grade at or above `level`; with
    /// none, the most senior such agent.
    GradeAtLeast { level: i64 },
    /// One person, or with none named every person of the project.
    Person {
        #[serde(default)]
        person_id: Option<String>,
        /// Told at once, at night too; otherwise when quiet hours end.
        #[serde(default)]
        urgent: bool,
    },
}

/// One step of a policy.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub target: Target,
    /// How long the target has to act before the next step takes the
    /// escalation; the last step may have none, and keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub act_within_hours: Option<i32>,
}

/// A policy: its steps, and how many times it starts again from the first
/// once the last has had its time.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub name: String,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub repeats: i32,
}

/// Which policy an escalation follows: the first rule that matches its kind
/// and group, a rule's empty field matching any.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    pub policy: String,
}

/// A project's policies, the rules choosing among them, and the one that
/// follows when no rule matches.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Policies {
    pub policies: Vec<Policy>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    pub default: String,
}

/// The policy a project starts with: its group's lead for 24 hours, then
/// its people, urgently. With no lead, the first step is passed over.
pub fn default_policies() -> Policies {
    Policies {
        policies: vec![Policy {
            name: "Lead, then the person".into(),
            steps: vec![
                Step {
                    target: Target::GroupLead,
                    act_within_hours: Some(24),
                },
                Step {
                    target: Target::Person {
                        person_id: None,
                        urgent: true,
                    },
                    act_within_hours: None,
                },
            ],
            repeats: 0,
        }],
        rules: Vec::new(),
        default: "Lead, then the person".into(),
    }
}

impl Policies {
    /// Every problem with the policies, at once.
    fn check(&self) -> Result<(), Error> {
        let mut problems = Vec::new();
        let mut names: Vec<&str> = Vec::new();
        for p in &self.policies {
            let name = p.name.trim();
            if name.is_empty() || name.chars().count() > 100 {
                problems.push("a policy's name is 1 to 100 characters".to_string());
            }
            if names.contains(&name) {
                problems.push(format!("two policies are called {name:?}"));
            }
            names.push(name);
            if p.steps.is_empty() || p.steps.len() > 10 {
                problems.push(format!("{name} has 1 to 10 steps"));
            }
            for (i, s) in p.steps.iter().enumerate() {
                let last = i + 1 == p.steps.len();
                match s.act_within_hours {
                    Some(h) if !(1..=720).contains(&h) => problems.push(format!(
                        "{name}'s step {}: the time to act is 1 to 720 hours",
                        i + 1
                    )),
                    None if !last => problems.push(format!(
                        "{name}'s step {} needs a time to act, as a step follows it",
                        i + 1
                    )),
                    _ => {}
                }
            }
            if !(0..=10).contains(&p.repeats) {
                problems.push(format!("{name} repeats 0 to 10 times"));
            }
            if p.repeats > 0 && p.steps.last().is_some_and(|s| s.act_within_hours.is_none()) {
                problems.push(format!(
                    "{name} repeats, so its last step needs a time to act too"
                ));
            }
        }
        for r in &self.rules {
            if !names.contains(&r.policy.trim()) {
                problems.push(format!("a rule names no policy called {:?}", r.policy));
            }
        }
        if !names.contains(&self.default.trim()) {
            problems.push(format!(
                "the default names no policy called {:?}",
                self.default
            ));
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(Error::Invalid(problems.join("; ")))
        }
    }

    /// The policy for an escalation of `kind` in `group`.
    fn choose(&self, kind: &str, group: Option<&str>) -> &Policy {
        let name = self
            .rules
            .iter()
            .find(|r| {
                r.kind.as_deref().is_none_or(|k| k == kind)
                    && r.group_id.as_deref().is_none_or(|g| Some(g) == group)
            })
            .map_or(self.default.as_str(), |r| r.policy.as_str());
        self.policies
            .iter()
            .find(|p| p.name == name)
            .or(self.policies.first())
            .expect("checked policies have at least the default")
    }

    fn named(&self, name: &str) -> Option<&Policy> {
        self.policies.iter().find(|p| p.name == name)
    }
}

/// The limits that make the server's own kinds stuck.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// Runs in a row ending in error before an agent is stuck.
    pub errors: i16,
    /// Hours an approval may wait before it is stuck.
    pub approval_hours: i16,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            errors: 2,
            approval_hours: 24,
        }
    }
}

/// A project's policies and limits; the defaults until it sets its own.
pub async fn settings<C: GenericClient>(
    c: &C,
    project_id: &str,
) -> Result<(Policies, Limits), Error> {
    let row = c
        .query_opt(
            "SELECT policies, errors, proposal_hours FROM agent_runtime.escalation_settings
             WHERE project_id::text = $1",
            &[&project_id],
        )
        .await?;
    Ok(match row {
        None => (default_policies(), Limits::default()),
        Some(r) => (
            serde_json::from_value(r.get(0))
                .map_err(|e| Error::Invalid(format!("stored policies: {e}")))?,
            Limits {
                errors: r.get(1),
                approval_hours: r.get(2),
            },
        ),
    })
}

/// Replaces a project's policies, checked whole, recorded as
/// `escalation_policies.set`.
pub async fn set_policies(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    p: &Policies,
) -> Result<Policies, Error> {
    p.check()?;
    let (_, limits) = settings(tx, project_id).await?;
    save(tx, project_id, p, limits).await?;
    record(
        tx,
        project_id,
        actor,
        "escalation_policies.set",
        project_id,
        json!({ "policies": p.policies.len(), "rules": p.rules.len(), "default": p.default }),
    )
    .await?;
    Ok(p.clone())
}

/// Sets a project's limits, recorded as `escalation_limits.set`.
pub async fn set_limits(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    l: Limits,
) -> Result<Limits, Error> {
    if !(1..=20).contains(&l.errors) || !(1..=720).contains(&l.approval_hours) {
        return Err(Error::Invalid(
            "errors in a row are 1 to 20, and a proposal waits 1 to 720 hours".into(),
        ));
    }
    let (policies, _) = settings(tx, project_id).await?;
    save(tx, project_id, &policies, l).await?;
    record(
        tx,
        project_id,
        actor,
        "escalation_limits.set",
        project_id,
        serde_json::to_value(l).unwrap_or_default(),
    )
    .await?;
    Ok(l)
}

async fn save(
    tx: &Transaction<'_>,
    project_id: &str,
    p: &Policies,
    l: Limits,
) -> Result<(), Error> {
    crate::keys::project(tx, project_id).await?;
    let doc = serde_json::to_value(p).map_err(|e| Error::Invalid(e.to_string()))?;
    tx.execute(
        "INSERT INTO agent_runtime.escalation_settings (project_id, policies, errors, proposal_hours)
         VALUES ($1::text::uuid, $2, $3, $4)
         ON CONFLICT (project_id) DO UPDATE SET policies = EXCLUDED.policies,
             errors = EXCLUDED.errors, proposal_hours = EXCLUDED.proposal_hours, updated_at = now()",
        &[&project_id, &doc, &l.errors, &l.approval_hours],
    )
    .await?;
    Ok(())
}

// Escalations.

/// Something stuck, as whatever noticed it describes it.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Stuck {
    pub kind: String,
    /// `agent`, `run`, `proposal`, or the application's own word.
    #[serde(default = "application")]
    pub subject_kind: String,
    pub subject_id: String,
    /// What people and agents read: the work's title, or the agent's name.
    pub title: String,
    /// Why it is stuck, in a sentence.
    pub reason: String,
    /// Where the application shows it.
    #[serde(default)]
    pub link: String,
    /// The group whose work it is, which chooses its lead.
    #[serde(default)]
    pub group_id: Option<String>,
    /// The agent whose work is stuck: never woken for its own.
    #[serde(default)]
    pub member_id: Option<String>,
}

fn application() -> String {
    "application".into()
}

/// One step an escalation took.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct StepTaken {
    pub step: i32,
    pub round: i32,
    /// `woken`, `told` or `skipped`.
    pub outcome: String,
    pub target: Value,
    /// Who was woken or told, or why the step was passed over.
    pub detail: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub at: DateTime<Utc>,
}

/// An escalation.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Escalation {
    pub id: String,
    pub kind: String,
    pub subject_kind: String,
    pub subject_id: String,
    pub title: String,
    pub reason: String,
    pub link: String,
    pub group_id: Option<String>,
    pub member_id: Option<String>,
    pub policy: String,
    pub step: i32,
    pub round: i32,
    #[serde(serialize_with = "crate::time::serialize")]
    pub step_since: DateTime<Utc>,
    /// The policy has no step left: it stays with its last target.
    pub exhausted: bool,
    /// `open` or `ended`.
    pub status: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub raised_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub ended_at: Option<DateTime<Utc>>,
    pub ended_by: Option<Actor>,
    pub ended_why: String,
    /// The steps taken, oldest first; only when one escalation is read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<StepTaken>>,
}

const COLUMNS: &str = "id::text, kind, subject_kind, subject_id, title, reason, link,
     group_id::text, member_id::text, policy, step, round, step_since, exhausted, status,
     raised_at, ended_at, ended_by_kind, ended_by_id, ended_why";

fn scan(r: &tokio_postgres::Row) -> Escalation {
    let (kind, id): (Option<String>, Option<String>) = (r.get(17), r.get(18));
    Escalation {
        id: r.get(0),
        kind: r.get(1),
        subject_kind: r.get(2),
        subject_id: r.get(3),
        title: r.get(4),
        reason: r.get(5),
        link: r.get(6),
        group_id: r.get(7),
        member_id: r.get(8),
        policy: r.get(9),
        step: r.get(10),
        round: r.get(11),
        step_since: r.get(12),
        exhausted: r.get(13),
        status: r.get(14),
        raised_at: r.get(15),
        ended_at: r.get(16),
        ended_by: kind.zip(id).map(|(kind, id)| Actor { kind, id }),
        ended_why: r.get(19),
        steps: None,
    }
}

/// Raises an escalation, unless one is open already for the same kind and
/// subject, and takes its first step. Recorded as `escalation.raised`.
/// Answers the escalation when it raised one.
pub async fn raise(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    s: &Stuck,
) -> Result<Option<Escalation>, Error> {
    let kind = s.kind.trim();
    if kind.is_empty() || kind.chars().count() > 60 {
        return Err(Error::Invalid(
            "an escalation's kind is 1 to 60 characters".into(),
        ));
    }
    if s.subject_id.trim().is_empty() || s.title.trim().is_empty() || s.reason.trim().is_empty() {
        return Err(Error::Invalid(
            "an escalation needs its subject_id, a title and a reason".into(),
        ));
    }
    let (policies, _) = settings(tx, project_id).await?;
    let policy = policies.choose(kind, s.group_id.as_deref());
    // `ON CONFLICT ... DO NOTHING` against the partial unique index: a
    // second sighting of the same stuck thing inserts nothing.
    let row = tx
        .query_opt(
            &format!(
                "INSERT INTO agent_runtime.escalations (project_id, kind, subject_kind, subject_id,
                     title, reason, link, group_id, member_id, policy)
                 VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, $8::text::uuid, $9::text::uuid, $10)
                 ON CONFLICT (project_id, kind, subject_id) WHERE status = 'open' DO NOTHING
                 RETURNING {COLUMNS}"
            ),
            &[
                &project_id,
                &kind,
                &s.subject_kind,
                &s.subject_id.trim(),
                &s.title.trim(),
                &s.reason.trim(),
                &s.link,
                &s.group_id,
                &s.member_id,
                &policy.name,
            ],
        )
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let e = scan(&row);
    record(
        tx,
        project_id,
        actor,
        "escalation.raised",
        &e.id,
        json!({ "kind": e.kind, "subject_kind": e.subject_kind, "subject_id": e.subject_id,
                "policy": e.policy }),
    )
    .await?;
    let policy = policy.clone();
    deliver(tx, project_id, &e, &policy).await?;
    get(tx, project_id, &e.id).await.map(Some)
}

/// Whom a target reaches, or why it cannot act.
enum Reach {
    // Boxed: a member is much larger than a list of ids, and an enum is as
    // large as its largest case.
    Agent(Box<org::Member>),
    People(Vec<String>),
}

/// Takes the escalation's present step: wakes or tells its target, or
/// passes over it to the next, starting the policy again when it repeats.
/// A pass that reaches nobody at all tells the project's people, so stuck
/// work is never told to no one.
async fn deliver(
    tx: &Transaction<'_>,
    project_id: &str,
    e: &Escalation,
    policy: &Policy,
) -> Result<(), Error> {
    let (mut step, mut round) = (e.step, e.round);
    // At most every step of every round once: a policy of targets that
    // all pass over stops here.
    let most = policy.steps.len() as i32 * (policy.repeats + 1);
    for _ in 0..most {
        let Some(s) = policy.steps.get(step as usize) else {
            break;
        };
        let target = serde_json::to_value(&s.target).unwrap_or_default();
        match reach(tx, project_id, e, &s.target).await? {
            Ok(Reach::Agent(m)) => {
                let task = format!(
                    "Work is stuck and needs you: {}. {}.\n\nLook into it and act on it, or answer it \
                     with the tool escalation_answer, escalation_id {}, saying what you did or why it \
                     can stay as it is.{}",
                    e.title,
                    e.reason.trim_end_matches('.'),
                    e.id,
                    if e.link.is_empty() {
                        String::new()
                    } else {
                        format!(" It is at {}.", e.link)
                    }
                );
                let wake = NewWake {
                    agent_id: m.id.clone(),
                    task,
                    labels: vec![format!("escalation:{}", e.id)],
                    key: Some(format!("escalation:{}:{round}:{step}", e.id)),
                    lane: Some(format!("escalation:{}", e.id)),
                    ..NewWake::default()
                };
                wakes::wake(tx, &actor(), project_id, "escalation", &wake, Some(&e.id)).await?;
                // Kept on the step, so the agent's answer can be checked.
                let mut target = target;
                target["woken_member_id"] = json!(m.id);
                took(
                    tx,
                    project_id,
                    e,
                    step,
                    round,
                    "woken",
                    &target,
                    &m.place.name,
                )
                .await?;
                return at(tx, &e.id, step, round, false).await;
            }
            Ok(Reach::People(people)) => {
                let severity = match s.target {
                    Target::Person { urgent: true, .. } => Severity::Urgent,
                    _ => Severity::Action,
                };
                tell(tx, e, &people, severity).await?;
                took(
                    tx,
                    project_id,
                    e,
                    step,
                    round,
                    "told",
                    &target,
                    &people.join(", "),
                )
                .await?;
                return at(tx, &e.id, step, round, false).await;
            }
            Err(why) => {
                took(tx, project_id, e, step, round, "skipped", &target, &why).await?;
            }
        }
        step += 1;
        if step as usize >= policy.steps.len() {
            if round >= policy.repeats {
                break;
            }
            step = 0;
            round += 1;
        }
    }
    // Nobody could be reached: the project's people, urgently.
    let people = notices::people_of(tx, project_id).await?;
    tell(tx, e, &people, Severity::Urgent).await?;
    let detail = if people.is_empty() {
        "no target could act, and the project has no people".to_string()
    } else {
        format!(
            "no target could act, so the project's people: {}",
            people.join(", ")
        )
    };
    let last = (policy.steps.len() as i32 - 1).max(0);
    took(
        tx,
        project_id,
        e,
        last,
        round,
        "told",
        &json!({ "kind": "person" }),
        &detail,
    )
    .await?;
    at(tx, &e.id, last, round, true).await
}

/// Who `target` reaches for `e`, or why it cannot act.
async fn reach(
    tx: &Transaction<'_>,
    project_id: &str,
    e: &Escalation,
    target: &Target,
) -> Result<Result<Reach, String>, Error> {
    let members = org::members(tx, project_id).await?;
    let member = match target {
        Target::Member { member_id } => members.iter().find(|m| &m.id == member_id).cloned(),
        Target::GroupLead => group_lead(tx, project_id, e, &members).await?,
        Target::Manager => e
            .member_id
            .as_ref()
            .and_then(|id| members.iter().find(|m| &m.id == id))
            .and_then(|m| m.place.manager_id.as_ref())
            .and_then(|id| members.iter().find(|m| &m.id == id))
            .cloned(),
        Target::LeadManager => match group_lead(tx, project_id, e, &members).await? {
            Some(l) => l
                .place
                .manager_id
                .as_ref()
                .and_then(|id| members.iter().find(|m| &m.id == id))
                .cloned(),
            None => None,
        },
        Target::GradeAtLeast { level } => {
            let grades = org::grades(tx, project_id).await?;
            let senior: Vec<(&org::Member, i64)> = members
                .iter()
                .filter(|m| m.status == "active")
                .filter_map(|m| {
                    let g = grades
                        .iter()
                        .find(|g| Some(&g.id) == m.place.grade_id.as_ref())?;
                    (i64::from(g.input.level) >= *level).then_some((m, i64::from(g.input.level)))
                })
                .collect();
            let people: Vec<String> = senior
                .iter()
                .filter_map(|(m, _)| m.person_id.clone())
                .collect();
            if !people.is_empty() {
                return Ok(Ok(Reach::People(people)));
            }
            senior
                .iter()
                .filter(|(m, _)| m.kind == "agent")
                .max_by(|a, b| a.1.cmp(&b.1).then(b.0.place.name.cmp(&a.0.place.name)))
                .map(|(m, _)| (*m).clone())
        }
        Target::Person { person_id, .. } => {
            let people = match person_id {
                Some(p) => {
                    let all = notices::people_of(tx, project_id).await?;
                    if !all.contains(p) {
                        return Ok(Err(format!("{p} is not one of the project's people")));
                    }
                    vec![p.clone()]
                }
                None => notices::people_of(tx, project_id).await?,
            };
            return Ok(if people.is_empty() {
                Err("the project has no people".into())
            } else {
                Ok(Reach::People(people))
            });
        }
    };
    let Some(m) = member else {
        return Ok(Err(match target {
            Target::GroupLead | Target::LeadManager if e.group_id.is_none() => {
                "the work belongs to no group".into()
            }
            Target::GroupLead => "the group has no lead".into(),
            Target::LeadManager => "the group's lead answers to no one".into(),
            Target::Manager if e.member_id.is_none() => "the work is no member's".into(),
            Target::Manager => "the member answers to no one".into(),
            Target::GradeAtLeast { level } => {
                format!("no member is of grade level {level} or above")
            }
            _ => "no such member".into(),
        }));
    };
    if m.kind == "person" {
        return Ok(match m.person_id {
            Some(p) => Ok(Reach::People(vec![p])),
            None => Err(format!("{} has no person", m.place.name)),
        });
    }
    if Some(&m.id) == e.member_id.as_ref() {
        return Ok(Err(format!(
            "{} is the agent whose work is stuck",
            m.place.name
        )));
    }
    if e.subject_kind == "approval" {
        return Ok(Err("only a person decides a proposal".into()));
    }
    let agent = agents::get(tx, project_id, &m.id).await?;
    if let Some(held) = runs::preflight(tx, project_id, &agent, &[], Utc::now()).await? {
        return Ok(Err(held));
    }
    Ok(Ok(Reach::Agent(Box::new(m))))
}

/// The lead of the escalation's group.
async fn group_lead(
    tx: &Transaction<'_>,
    project_id: &str,
    e: &Escalation,
    members: &[org::Member],
) -> Result<Option<org::Member>, Error> {
    let Some(group) = &e.group_id else {
        return Ok(None);
    };
    let lead = org::groups(tx, project_id)
        .await?
        .into_iter()
        .find(|g| &g.id == group)
        .and_then(|g| g.input.lead_id);
    Ok(lead.and_then(|id| members.iter().find(|m| m.id == id).cloned()))
}

/// Tells `people` of `e`, keyed by the escalation, so ending it clears them.
/// The notice links where the application said, or else to the
/// escalation's page in the console (RFC 0061).
async fn tell(
    tx: &Transaction<'_>,
    e: &Escalation,
    people: &[String],
    severity: Severity,
) -> Result<(), Error> {
    let link = if e.link.is_empty() {
        format!("/escalations/{}", e.id)
    } else {
        e.link.clone()
    };
    let notice = Notice::new("escalation.raised", severity, &e.title)
        .body(&e.reason)
        .key(&notice_key(&e.id))
        .link(&link);
    notices::tell(tx, people, &notice).await?;
    Ok(())
}

fn notice_key(id: &str) -> String {
    format!("escalation:{id}")
}

/// The escalation a notice's key names, when it is an escalation's.
pub(crate) fn id_of_key(key: &str) -> Option<&str> {
    key.strip_prefix("escalation:")
}

/// Records one step taken, as a row and as `escalation.stepped`.
#[allow(clippy::too_many_arguments)]
async fn took(
    tx: &Transaction<'_>,
    project_id: &str,
    e: &Escalation,
    step: i32,
    round: i32,
    outcome: &str,
    target: &Value,
    detail: &str,
) -> Result<(), Error> {
    tx.execute(
        "INSERT INTO agent_runtime.escalation_steps (escalation_id, step, round, outcome, target, detail)
         VALUES ($1::text::uuid, $2, $3, $4, $5, $6)",
        &[&e.id, &step, &round, &outcome, target, &detail],
    )
    .await?;
    record(
        tx,
        project_id,
        &actor(),
        "escalation.stepped",
        &e.id,
        json!({ "step": step, "round": round, "outcome": outcome, "target": target,
                "detail": detail }),
    )
    .await
}

/// Puts the escalation at `step` of `round`, its time to act from now.
async fn at(
    tx: &Transaction<'_>,
    id: &str,
    step: i32,
    round: i32,
    exhausted: bool,
) -> Result<(), Error> {
    tx.execute(
        "UPDATE agent_runtime.escalations SET step = $2, round = $3, step_since = now(),
             exhausted = $4
         WHERE id::text = $1",
        &[&id, &step, &round, &exhausted],
    )
    .await?;
    Ok(())
}

/// Takes the escalation on to its next step: its target's time passed, or
/// it could not act. One already ended, or whose policy has no step left,
/// stays as it is.
async fn step_on(tx: &Transaction<'_>, project_id: &str, id: &str) -> Result<(), Error> {
    let e = lock(tx, project_id, id).await?;
    if e.status != "open" || e.exhausted {
        return Ok(());
    }
    let (policies, _) = settings(tx, project_id).await?;
    let policy = policies
        .named(&e.policy)
        .cloned()
        .unwrap_or_else(|| policies.choose(&e.kind, e.group_id.as_deref()).clone());
    let (mut step, mut round) = (e.step + 1, e.round);
    if step as usize >= policy.steps.len() {
        if round >= policy.repeats {
            // The last target keeps it.
            return at(tx, &e.id, e.step, e.round, true).await;
        }
        step = 0;
        round += 1;
    }
    let next = Escalation { step, round, ..e };
    deliver(tx, project_id, &next, &policy).await
}

async fn lock(tx: &Transaction<'_>, project_id: &str, id: &str) -> Result<Escalation, Error> {
    let row = tx
        .query_opt(
            &format!(
                "SELECT {COLUMNS} FROM agent_runtime.escalations
                 WHERE project_id::text = $1 AND id::text = $2 FOR UPDATE"
            ),
            &[&project_id, &id],
        )
        .await?
        .ok_or_else(|| Error::NotFound(format!("escalation {id}")))?;
    Ok(scan(&row))
}

/// Ends an open escalation with why, recorded as `escalation.ended` by
/// `actor`, and clears its notices. Answers it as it then is; one already
/// ended is answered as it was.
pub async fn end(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
    why: &str,
) -> Result<Escalation, Error> {
    let e = lock(tx, project_id, id).await?;
    if e.status != "open" {
        return Ok(e);
    }
    tx.execute(
        "UPDATE agent_runtime.escalations SET status = 'ended', ended_at = now(),
             ended_by_kind = $2, ended_by_id = $3, ended_why = $4
         WHERE id::text = $1",
        &[&id, &actor.kind, &actor.id, &why.trim()],
    )
    .await?;
    notices::acknowledge(tx, &notice_key(id)).await?;
    record(
        tx,
        project_id,
        actor,
        "escalation.ended",
        id,
        json!({ "kind": e.kind, "why": why.trim() }),
    )
    .await?;
    get(tx, project_id, id).await
}

/// Ends the open escalations about `subject_id`, of `kind` when given.
/// Answers how many it ended.
pub async fn end_subject(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    kind: Option<&str>,
    subject_id: &str,
    why: &str,
) -> Result<usize, Error> {
    let ids: Vec<String> = tx
        .query(
            "SELECT id::text FROM agent_runtime.escalations
             WHERE project_id::text = $1 AND subject_id = $2 AND status = 'open'
               AND ($3::text IS NULL OR kind = $3)",
            &[&project_id, &subject_id, &kind],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    for id in &ids {
        end(tx, actor, project_id, id, why).await?;
    }
    Ok(ids.len())
}

/// A target answers: it leaves the work as it is, or says what it did.
/// An agent may answer only an escalation it was woken for; a person any
/// of the project's. Recorded as `escalation.answered`, then ended.
pub async fn answer(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
    answer: &str,
) -> Result<Escalation, Error> {
    let answer = answer.trim();
    if answer.is_empty() || answer.chars().count() > 1000 {
        return Err(Error::Invalid(
            "say what you did, or why it can stay, in up to 1,000 characters".into(),
        ));
    }
    let e = lock(tx, project_id, id).await?;
    if e.status != "open" {
        return Err(Error::Invalid(format!("escalation {id} has ended")));
    }
    if actor.kind == "agent" {
        let woken = tx
            .query_opt(
                "SELECT 1 FROM agent_runtime.escalation_steps
                 WHERE escalation_id::text = $1 AND outcome = 'woken'
                   AND target->>'woken_member_id' = $2
                 LIMIT 1",
                &[&id, &actor.id],
            )
            .await?;
        if woken.is_none() {
            return Err(Error::Forbidden(format!(
                "escalation {id} was not given to you"
            )));
        }
    }
    record(
        tx,
        project_id,
        actor,
        "escalation.answered",
        id,
        json!({ "answer": answer }),
    )
    .await?;
    end(tx, actor, project_id, id, &format!("answered: {answer}")).await
}

/// One escalation, with the steps it took.
pub async fn get<C: GenericClient>(c: &C, project_id: &str, id: &str) -> Result<Escalation, Error> {
    let row = c
        .query_opt(
            &format!(
                "SELECT {COLUMNS} FROM agent_runtime.escalations
                 WHERE project_id::text = $1 AND id::text = $2"
            ),
            &[&project_id, &id],
        )
        .await?
        .ok_or_else(|| Error::NotFound(format!("escalation {id}")))?;
    let mut e = scan(&row);
    let steps = c
        .query(
            "SELECT step, round, outcome, target, detail, at FROM agent_runtime.escalation_steps
             WHERE escalation_id::text = $1 ORDER BY id",
            &[&id],
        )
        .await?;
    e.steps = Some(
        steps
            .iter()
            .map(|r| StepTaken {
                step: r.get(0),
                round: r.get(1),
                outcome: r.get(2),
                target: r.get(3),
                detail: r.get(4),
                at: r.get(5),
            })
            .collect(),
    );
    Ok(e)
}

/// Which escalations to list.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Filter {
    /// `open` (the default) or `ended`.
    pub status: Option<String>,
    pub kind: Option<String>,
    pub subject_id: Option<String>,
    pub limit: Option<i64>,
}

/// The project's escalations, newest first.
pub async fn list<C: GenericClient>(
    c: &C,
    project_id: &str,
    f: &Filter,
) -> Result<Vec<Escalation>, Error> {
    let status = f.status.clone().unwrap_or_else(|| "open".into());
    let limit = f.limit.unwrap_or(50).clamp(1, 200);
    let rows = c
        .query(
            &format!(
                "SELECT {COLUMNS} FROM agent_runtime.escalations
                 WHERE project_id::text = $1 AND status = $2
                   AND ($3::text IS NULL OR kind = $3) AND ($4::text IS NULL OR subject_id = $4)
                 ORDER BY raised_at DESC, id LIMIT $5"
            ),
            &[&project_id, &status, &f.kind, &f.subject_id, &limit],
        )
        .await?;
    Ok(rows.iter().map(scan).collect())
}

// The kinds the server raises.

/// After a run ends, in its transaction: runs of its agent ending in error
/// as many times in a row as the limit raise `errors`, a run that ends
/// `done` ends it, and one a guardrail stopped raises `breaker`.
pub async fn after_run_ended(
    tx: &Transaction<'_>,
    project_id: &str,
    run: &Run,
) -> Result<(), Error> {
    let outcome = run.outcome.as_deref().unwrap_or("");
    match outcome {
        runs::outcome::DONE => {
            end_subject(
                tx,
                &actor(),
                project_id,
                Some(ERRORS),
                &run.agent_id,
                "its next run ended done",
            )
            .await?;
        }
        // A run that reached its time limit did not finish either
        // (RFC 0039), so it counts with the errors.
        runs::outcome::FAILED | runs::outcome::TIMED_OUT => {
            let (_, limits) = settings(tx, project_id).await?;
            let last: Vec<Option<String>> = tx
                .query(
                    "SELECT outcome FROM agent_runtime.runs
                     WHERE member_id::text = $1 AND status = 'ended'
                       AND outcome IS DISTINCT FROM $3::text
                     ORDER BY ended_at DESC, id DESC LIMIT $2",
                    &[
                        &run.agent_id,
                        &i64::from(limits.errors),
                        &runs::outcome::BLOCKED,
                    ],
                )
                .await?
                .iter()
                .map(|r| r.get(0))
                .collect();
            let stuck = last.len() == limits.errors as usize
                && last.iter().all(|o| {
                    matches!(
                        o.as_deref(),
                        Some(runs::outcome::FAILED | runs::outcome::TIMED_OUT)
                    )
                });
            if stuck {
                let m = org::member(tx, project_id, &run.agent_id).await?;
                let s = Stuck {
                    kind: ERRORS.into(),
                    subject_kind: "agent".into(),
                    subject_id: m.id.clone(),
                    title: format!("{}'s runs keep failing", m.place.name),
                    reason: format!(
                        "Its last {} runs did not finish, the latest with: {}",
                        limits.errors, run.reason
                    ),
                    link: String::new(),
                    group_id: m.place.group_id.clone(),
                    member_id: Some(m.id),
                };
                raise(tx, &actor(), project_id, &s).await?;
            }
        }
        runs::outcome::GUARDRAIL => {
            let m = org::member(tx, project_id, &run.agent_id).await?;
            let s = Stuck {
                kind: BREAKER.into(),
                subject_kind: "run".into(),
                subject_id: run.id.clone(),
                title: format!("A guardrail stopped {}'s run", m.place.name),
                reason: run.reason.clone(),
                link: String::new(),
                group_id: m.place.group_id.clone(),
                member_id: Some(m.id),
            };
            raise(tx, &actor(), project_id, &s).await?;
        }
        _ => {}
    }
    Ok(())
}

/// A proposal decided or expired ends its escalation, in that transaction.
pub async fn after_proposal(
    tx: &Transaction<'_>,
    project_id: &str,
    proposal_id: &str,
    status: &str,
) -> Result<(), Error> {
    end_subject(
        tx,
        &actor(),
        project_id,
        Some(PROPOSAL),
        proposal_id,
        &format!("the proposal was {status}"),
    )
    .await?;
    Ok(())
}

/// A shift woken for escalations was refused by its agent's gate: each
/// goes on to its next step at once, the refusal on record.
pub async fn refused(pool: &Pool, ids: &[String], reason: &str) -> Result<(), Error> {
    for id in ids {
        let mut conn = pool.get().await?;
        let tx = conn.transaction().await?;
        let row = tx
            .query_opt(
                "SELECT project_id::text FROM agent_runtime.escalations
                 WHERE id::text = $1 AND status = 'open'",
                &[id],
            )
            .await?;
        let Some(row) = row else {
            continue;
        };
        let project_id: String = row.get(0);
        let e = lock(&tx, &project_id, id).await?;
        took(
            &tx,
            &project_id,
            &e,
            e.step,
            e.round,
            "skipped",
            &json!({ "kind": "agent" }),
            &format!("its run was held: {reason}"),
        )
        .await?;
        step_on(&tx, &project_id, id).await?;
        tx.commit().await?;
    }
    Ok(())
}

/// What one round of the timed checks did.
#[derive(Debug, Default, PartialEq)]
pub struct Checked {
    pub raised: usize,
    pub stepped: usize,
}

/// The timed checks, as at `now`: proposals waiting past their project's
/// limit are raised, and escalations whose target's time to act has
/// passed go on to their next step.
pub async fn check(pool: &Pool, now: DateTime<Utc>) -> Result<Checked, Error> {
    let mut done = Checked::default();
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let waiting = tx
        .query(
            "SELECT p.project_id::text, p.id::text, p.tool, p.member_id::text, p.created_at,
                    coalesce(s.proposal_hours, 24::smallint)
             FROM agent_runtime.proposals p
             LEFT JOIN agent_runtime.escalation_settings s ON s.project_id = p.project_id
             WHERE p.status = 'pending'
               AND p.created_at < $1::timestamptz - make_interval(hours => coalesce(s.proposal_hours, 24)::int)
               AND NOT EXISTS (SELECT 1 FROM agent_runtime.escalations e
                               WHERE e.kind = 'proposal' AND e.subject_id = p.id::text)",
            &[&now],
        )
        .await?;
    for r in &waiting {
        let (project, id, tool, agent): (String, String, String, Option<String>) =
            (r.get(0), r.get(1), r.get(2), r.get(3));
        let (since, hours): (DateTime<Utc>, i16) = (r.get(4), r.get(5));
        // An application's proposal (RFC 0027) has no agent: it belongs to
        // no group, and no member's chain of command is walked for it.
        let m = match &agent {
            Some(agent) => Some(org::member(&*tx, &project, agent).await?),
            None => None,
        };
        let who = m
            .as_ref()
            .map_or("An application".to_string(), |m| m.place.name.clone());
        let s = Stuck {
            kind: PROPOSAL.into(),
            subject_kind: "approval".into(),
            subject_id: id,
            title: format!("{who} asks to use {tool}, and waits"),
            reason: format!(
                "The proposal has waited {} hours, past the {hours} hours allowed",
                (now - since).num_hours()
            ),
            link: String::new(),
            group_id: m.as_ref().and_then(|m| m.place.group_id.clone()),
            member_id: m.map(|m| m.id),
        };
        done.raised += usize::from(raise(&tx, &actor(), &project, &s).await?.is_some());
    }
    tx.commit().await?;

    // Escalations whose present target's time to act has passed.
    let open = {
        let conn = pool.get().await?;
        conn.query(
            "SELECT e.project_id::text, e.id::text, e.policy, e.step, e.step_since,
                    coalesce(s.policies, 'null'::jsonb)
             FROM agent_runtime.escalations e
             LEFT JOIN agent_runtime.escalation_settings s ON s.project_id = e.project_id
             WHERE e.status = 'open' AND NOT e.exhausted",
            &[],
        )
        .await?
    };
    for r in &open {
        let (project, id, policy, step, since): (String, String, String, i32, DateTime<Utc>) =
            (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4));
        let doc: Value = r.get(5);
        let policies: Policies = serde_json::from_value(doc).unwrap_or_else(|_| default_policies());
        let hours = policies
            .named(&policy)
            .and_then(|p| p.steps.get(step as usize))
            .and_then(|s| s.act_within_hours);
        let Some(hours) = hours else {
            continue;
        };
        if since + Duration::hours(i64::from(hours)) > now {
            continue;
        }
        let mut conn = pool.get().await?;
        let tx = conn.transaction().await?;
        step_on(&tx, &project, &id).await?;
        tx.commit().await?;
        done.stepped += 1;
    }
    Ok(done)
}

async fn record(
    tx: &Transaction<'_>,
    project_id: &str,
    actor: &Actor,
    action: &str,
    id: &str,
    data: Value,
) -> Result<(), Error> {
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: action.into(),
            target_kind: "escalation".into(),
            target_id: id.to_string(),
            data: audit::data(&data),
        },
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_policy_is_the_lead_then_the_person() {
        let p = default_policies();
        assert!(p.check().is_ok());
        let chosen = p.choose(ERRORS, None);
        assert_eq!(chosen.steps[0].target, Target::GroupLead);
        assert_eq!(
            serde_json::to_value(&chosen.steps[1].target).unwrap(),
            json!({ "kind": "person", "person_id": null, "urgent": true })
        );
    }

    #[test]
    fn rules_choose_by_kind_and_group_and_policies_are_checked_whole() {
        let mut p = default_policies();
        p.policies.push(Policy {
            name: "People only".into(),
            steps: vec![Step {
                target: Target::Person {
                    person_id: None,
                    urgent: false,
                },
                act_within_hours: Some(4),
            }],
            repeats: 2,
        });
        p.rules.push(Rule {
            kind: Some("blocked".into()),
            group_id: Some("g1".into()),
            policy: "People only".into(),
        });
        assert!(p.check().is_ok());
        assert_eq!(p.choose("blocked", Some("g1")).name, "People only");
        assert_eq!(
            p.choose("blocked", Some("g2")).name,
            "Lead, then the person"
        );

        let bad = Policies {
            policies: vec![Policy {
                name: "Broken".into(),
                steps: vec![
                    Step {
                        target: Target::GroupLead,
                        act_within_hours: None,
                    },
                    Step {
                        target: Target::LeadManager,
                        act_within_hours: Some(0),
                    },
                ],
                repeats: 1,
            }],
            rules: vec![Rule {
                kind: None,
                group_id: None,
                policy: "Missing".into(),
            }],
            default: "Gone".into(),
        };
        let why = bad.check().unwrap_err().to_string();
        for part in [
            "step 1 needs a time to act",
            "step 2: the time to act is 1 to 720 hours",
            "a rule names no policy called \"Missing\"",
            "the default names no policy called \"Gone\"",
        ] {
            assert!(why.contains(part), "{why} lacks {part}");
        }
    }
}
