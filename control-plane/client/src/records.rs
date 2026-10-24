//! The API's records, as `openapi.json` describes them. Each is what the
//! server answers; the ones named `...Input` and `New...` are what a
//! request sends. A test reads every record back from a running server,
//! so a field the server renames is caught here.
//!
//! `#[serde(default)]` lets a field the server may leave out read as its
//! empty value; `#[serde(flatten)]` reads a record that the description
//! builds from two (`allOf`) as one struct inside another.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Who did something, in the audit chain and on records: a key, a person,
/// an agent or the server, by id.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Actor {
    pub kind: String,
    pub id: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub created_at: DateTime<Utc>,
}

/// An application's API key; its secret is shown only when it is made.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Key {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub prefix: String,
    pub scopes: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

/// A key just made, with its secret, `af_...`, shown only now.
#[derive(Clone, Debug, Deserialize)]
pub struct NewKey {
    pub key: Key,
    pub secret: String,
}

/// One event of the project's audit chain.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Event {
    pub seq: i64,
    pub occurred_at: DateTime<Utc>,
    pub actor: Actor,
    pub action: String,
    pub target_kind: String,
    pub target_id: String,
    pub data: Value,
    pub hash: String,
}

/// A page of the audit chain, newest first, and the next page's `before`.
#[derive(Clone, Debug, Deserialize)]
pub struct AuditPage {
    pub events: Vec<Event>,
    pub before: Option<i64>,
}

/// What recomputing the chain found.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Verification {
    pub ok: bool,
    pub events: i64,
    #[serde(default)]
    pub head: Option<String>,
    #[serde(default)]
    pub broken_at: Option<i64>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Person {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub created_at: DateTime<Utc>,
    /// How many passkeys the person has registered.
    pub passkeys: i64,
}

/// A person invited, with the one-time invite, `fi_...`, shown only now.
#[derive(Clone, Debug, Deserialize)]
pub struct Invited {
    pub person: Person,
    pub invite: String,
    pub expires_at: DateTime<Utc>,
}

/// A passkey ceremony started: its id, and the options the browser takes.
#[derive(Clone, Debug, Deserialize)]
pub struct Ceremony {
    pub ceremony: String,
    pub options: Value,
}

/// A person signed in, with their session, `fs_...`, shown only now.
#[derive(Clone, Debug, Deserialize)]
pub struct SignedIn {
    pub person: Person,
    pub session: String,
}

/// A grade as the application defines it: its limits and what it may
/// decide.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct GradeInput {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub level: i64,
    #[serde(default)]
    pub max_tier: Option<i64>,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub daily_budget_max: Option<f64>,
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    #[serde(default)]
    pub may_decide: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Grade {
    pub id: String,
    #[serde(flatten)]
    pub input: GradeInput,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct RoleInput {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tools: Vec<String>,
    /// An agent's starting settings, for agents given this role.
    #[serde(default)]
    pub settings: Value,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Role {
    pub id: String,
    #[serde(flatten)]
    pub input: RoleInput,
    pub created_at: DateTime<Utc>,
}

/// A group: a team, a department, a desk.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct GroupInput {
    pub name: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    /// A member of this group who leads it.
    #[serde(default)]
    pub lead_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Group {
    pub id: String,
    #[serde(flatten)]
    pub input: GroupInput,
    pub created_at: DateTime<Utc>,
}

/// A member's place: the parts that may change.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Place {
    pub name: String,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub role_id: Option<String>,
    #[serde(default)]
    pub grade_id: Option<String>,
    /// The member this one answers to.
    #[serde(default)]
    pub manager_id: Option<String>,
}

/// A member to add: an agent, or a person by their id.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct NewMember {
    /// `agent` or `person`.
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub person_id: Option<String>,
    #[serde(flatten)]
    pub place: Place,
}

/// A person or an agent in the project.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Member {
    pub id: String,
    pub kind: String,
    pub person_id: Option<String>,
    #[serde(flatten)]
    pub place: Place,
    /// `active`, `paused` or `retired`.
    pub status: String,
    pub created_at: DateTime<Utc>,
}

/// A tool in the project's catalog.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Tool {
    pub name: String,
    /// `connector`, `webhook` or `library`.
    pub kind: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub outside: bool,
    /// The JSON Schema of its arguments; none sent takes any object.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub input_schema: Value,
    /// A webhook tool's address.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(default)]
    pub needs_approval: bool,
    /// How long a proposal of it waits; 0 sends the server's default.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub approval_hours: i64,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// A provider profile: an agent-workspace service agents run through.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    #[serde(default, skip_serializing)]
    pub id: String,
    pub name: String,
    pub kind: String,
    pub service_url: String,
    /// The variable the server reads the service's key from.
    pub key_env: String,
    #[serde(default, skip_serializing)]
    pub created_at: Option<DateTime<Utc>>,
}

/// A compute tier: the model and profile one level of task runs on.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Tier {
    #[serde(default, skip_serializing)]
    pub tier: i64,
    pub model: String,
    pub profile_id: String,
    pub harness: String,
    #[serde(default)]
    pub thinking: bool,
}

/// An agent's settings, as one revision keeps them.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    pub instructions: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<i64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub harness: String,
    pub daily_budget_usd: f64,
    /// A run's time limit; 0 sends the server's default, 15.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub run_minutes: i64,
    /// 0 follows the project's.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub runs_per_day: i64,
    /// None starts with the role's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    #[serde(default)]
    pub hosts: Vec<String>,
}

/// An agent: its member and its current settings.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Agent {
    pub member: Member,
    pub revision: i64,
    pub settings: Settings,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Revision {
    pub revision: i64,
    pub settings: Settings,
    pub created_at: DateTime<Utc>,
    pub created_by: Actor,
}

/// A run: one task given to one agent.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Run {
    pub id: String,
    pub agent_id: String,
    #[serde(default)]
    pub revision: Option<i64>,
    pub task: String,
    /// `queued`, `running` or `ended`.
    pub status: String,
    /// When ended: `done`, `error`, `stopped`, `refused`, `breaker`,
    /// `budget` or `lost`.
    pub outcome: Option<String>,
    /// Why it was refused or stopped, in words.
    pub reason: String,
    pub budget_usd: f64,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub harness: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub ended_at: Option<DateTime<Utc>>,
    pub project_id: String,
    pub last_seq: i64,
    /// The agent's final reply: its own account, not evidence.
    pub answer: String,
    pub cost_usd: f64,
    pub labels: Vec<String>,
}

/// A hold in force: a reason no run starts.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Hold {
    pub id: String,
    /// `stop_all` (the kill switch), `draining` or `paused`.
    pub kind: String,
    pub group_id: Option<String>,
    pub reason: String,
    pub set_at: DateTime<Utc>,
    pub set_by: Actor,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct NewHold {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    pub reason: String,
}

/// A tool call waiting for a person.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Proposal {
    pub id: String,
    pub run_id: String,
    pub agent_id: String,
    pub tool: String,
    pub arguments: Value,
    /// The run had read something from outside before it proposed this.
    pub untrusted: bool,
    /// `pending`, `approved`, `declined` or `expired`.
    pub status: String,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub decided_by: Option<Actor>,
    #[serde(default)]
    pub decided_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub result: Option<Value>,
    pub failure: String,
    #[serde(default)]
    pub done_at: Option<DateTime<Utc>>,
}

/// A connector's manifest, and whether the project has set each key.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Connector {
    pub name: String,
    pub title: String,
    pub hosts: Vec<String>,
    pub actions: Vec<ConnectorAction>,
    pub limits: Limits,
    pub secrets: Vec<SecretState>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ConnectorAction {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub outside: bool,
    pub needs_approval: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Limits {
    pub per_minute: i64,
    pub per_day: i64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct SecretState {
    pub name: String,
    /// Whether it is set; `None` when the broker cannot be reached.
    pub set: Option<bool>,
}

/// The broker's store: where keys are kept and whether it can be read.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Store {
    /// `ok` or `down`.
    pub status: String,
    pub detail: String,
    #[serde(default)]
    pub describe: String,
    #[serde(default)]
    pub writable: bool,
}

/// The connectors, and the broker's store.
#[derive(Clone, Debug, Deserialize)]
pub struct Connectors {
    pub connectors: Vec<Connector>,
    pub store: Store,
}

/// What came of trying a key against its service.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Checked {
    pub ok: bool,
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct NewBudget {
    /// `project`, `group`, `member` or `label`.
    pub scope: String,
    /// The group's or member's id, or the label; empty for the project.
    pub scope_id: String,
    /// `day`, `week` or `month`, in UTC.
    pub period: String,
    pub limit_usd: f64,
}

/// A budget, with what it has spent in its period.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Budget {
    pub id: String,
    pub scope: String,
    pub scope_id: String,
    pub period: String,
    pub limit_usd: f64,
    pub spent_usd: f64,
    pub period_start: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}
