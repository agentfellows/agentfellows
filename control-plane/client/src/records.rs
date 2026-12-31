//! The API's records, as `openapi.json` describes them. Each is what the
//! server answers; the ones named `...Input` and `New...` are what a
//! request sends. A test reads every record back from a running server,
//! so a field the server renames is caught here.
//!
//! `#[serde(default)]` lets a field the server may leave out read as its
//! empty value; `#[serde(flatten)]` reads a record that the description
//! builds from two (`allOf`) as one struct inside another.
//!
//! Values the API fixes to a few words are enums. Each has an `Unknown`
//! case, read for a word a newer server sends that this client does not
//! know yet, so an older client keeps working; `#[non_exhaustive]` makes a
//! `match` on one keep a `_` arm for the words still to come.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// An enum of the API's words, written as they are on the wire
/// (`snake_case`), with an `Unknown` case for any other. The `$(#[$doc])*`
/// parts carry each case's doc comment through.
macro_rules! words {
    ($(#[$meta:meta])* $name:ident { $($(#[$doc:meta])* $case:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        #[non_exhaustive]
        pub enum $name {
            $($(#[$doc])* $case,)+
            /// A word this client does not know: a newer server's.
            #[serde(other)]
            Unknown,
        }
    };
}

words! {
    /// What a member is.
    MemberKind { Person, Agent }
}

words! {
    /// Whether a member's runs may start.
    MemberStatus {
        Active,
        /// It starts no run until it is resumed.
        Paused,
        /// For good: it leads no group and its runs were stopped.
        Retired,
    }
}

words! {
    /// How a tool is done.
    ToolKind {
        /// A connector's action, done by the broker with a key.
        Connector,
        /// The application's own action, posted to its address, signed.
        Webhook,
        /// One of the server's own libraries, such as memory.
        Library,
    }
}

words! {
    /// Where a run is.
    RunStatus { Queued, Running, Ended }
}

words! {
    /// How a run ended.
    Outcome {
        Done,
        Failed,
        /// Stopped by a person, a key, the kill switch or a retirement.
        Cancelled,
        /// Held at pre-flight; its reason says why.
        Blocked,
        /// A guardrail rule stopped it.
        Guardrail,
        /// It spent its budget.
        BudgetExceeded,
        /// agent-workspace no longer knew its session.
        Interrupted,
        /// It reached its time limit.
        TimedOut,
    }
}

words! {
    /// A reason no run starts.
    HoldKind {
        /// The kill switch.
        StopAll,
        /// An update is on its way.
        Draining,
        /// One group, and the groups under it.
        Paused,
    }
}

words! {
    /// Where an approval request is.
    ApprovalStatus { Pending, Approved, Declined, Expired }
}

words! {
    /// A person's decision on an approval request.
    Decision { Approve, Decline }
}

words! {
    /// How a tool's approval requests are decided (RFC 0011).
    DecideWith {
        /// The person's passkey signs each decision.
        Passkey,
        /// Any of the person's sessions decides, a device's included.
        Session,
    }
}

words! {
    /// A budget's period, in UTC; a week starts on Monday.
    Period { Day, Week, Month }
}

words! {
    /// How much a notification matters, which decides when its person hears of it.
    Severity {
        /// Good to know: in the person's daily digest.
        Info,
        /// Someone should act: sent when the person's quiet hours end.
        Action,
        /// Someone should look now: sent at once, at night too.
        Urgent,
    }
}

words! {
    /// Where a notification is on its way to its person.
    NotificationStatus {
        /// Not yet routed by the server's rules.
        New,
        Routed,
        /// Not sent: its key was said again too soon.
        Suppressed,
    }
}

/// What a budget limits: the project, a group (with its subgroups), a
/// member or a label. On the wire it is two fields, `scope` and
/// `scope_id`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "ScopeFields", into = "ScopeFields")]
#[non_exhaustive]
pub enum Scope {
    Project,
    /// A group, by id.
    Group(String),
    /// A member, by id.
    Member(String),
    /// A label, such as `story:42`.
    Label(String),
    /// A kind of scope this client does not know: a newer server's.
    Unknown(String),
}

/// The two fields a [`Scope`] is written as.
#[derive(Serialize, Deserialize)]
struct ScopeFields {
    scope: String,
    #[serde(default)]
    scope_id: String,
}

impl From<ScopeFields> for Scope {
    fn from(f: ScopeFields) -> Scope {
        match f.scope.as_str() {
            "project" => Scope::Project,
            "group" => Scope::Group(f.scope_id),
            "member" => Scope::Member(f.scope_id),
            "label" => Scope::Label(f.scope_id),
            _ => Scope::Unknown(f.scope),
        }
    }
}

impl From<Scope> for ScopeFields {
    fn from(s: Scope) -> ScopeFields {
        let (scope, scope_id) = match s {
            Scope::Project => ("project", String::new()),
            Scope::Group(id) => ("group", id),
            Scope::Member(id) => ("member", id),
            Scope::Label(label) => ("label", label),
            Scope::Unknown(word) => {
                return ScopeFields {
                    scope: word,
                    scope_id: String::new(),
                };
            }
        };
        ScopeFields {
            scope: scope.to_string(),
            scope_id,
        }
    }
}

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
    /// Who made it; empty from a server older than RFC 0061.
    #[serde(default)]
    pub made_by: Option<Actor>,
    /// When a request with it was last answered, to the minute.
    #[serde(default)]
    pub last_used_at: Option<DateTime<Utc>>,
    /// When it stops working; never when `None`.
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
    /// The key that replaced it when it was rotated.
    #[serde(default)]
    pub replaced_by: Option<String>,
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

/// One area of the chain's actions, with how many events it has.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct AuditArea {
    /// The part of the action before its dot.
    pub area: String,
    pub events: i64,
    /// How many of them are routine: an application's own calls of a
    /// connection's actions and the key uses they cause.
    #[serde(default)]
    pub routine: i64,
}

/// An event of the application's own to record in the chain.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct NewAuditEvent {
    /// Who the application says acted: kept in the event's data as `by`.
    pub actor: Actor,
    /// `noun.verb`, lower-case words joined by dots and underscores.
    pub action: String,
    pub target_kind: String,
    pub target_id: String,
    /// An object without a `by` field, at most 64 KiB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl NewAuditEvent {
    pub fn new(
        actor_kind: &str,
        actor_id: &str,
        action: &str,
        target_kind: &str,
        target_id: &str,
    ) -> NewAuditEvent {
        NewAuditEvent {
            actor: Actor {
                kind: actor_kind.to_string(),
                id: actor_id.to_string(),
            },
            action: action.to_string(),
            target_kind: target_kind.to_string(),
            target_id: target_id.to_string(),
            data: None,
        }
    }

    pub fn data(mut self, data: Value) -> NewAuditEvent {
        self.data = Some(data);
        self
    }
}

words! {
    /// Where a shift is in its life.
    ShiftStatus { Running, Done, Failed, Refused, Deferred, Waiting, Cancelled }
}

words! {
    /// What an agent's pre-flight said about a shift.
    ShiftGate { Allow, Refuse, Retry, Error }
}

/// A wake as the server kept it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct WakeRecord {
    pub id: i64,
    pub agent_id: String,
    /// What woke the agent, such as `api`, `escalation` or `schedule`.
    pub source: String,
    pub key: Option<String>,
    pub task: String,
    pub labels: Vec<String>,
    /// The application is asked at shift time what to run.
    pub prepare: bool,
    pub escalation_id: Option<String>,
    /// The application's own data the wake carried.
    pub data: Value,
    pub created_at: DateTime<Utc>,
    /// The shift that answered it; none while it waits.
    pub shift: Option<String>,
}

/// One shift of an agent: what agent-shift made of its wakes.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Shift {
    pub key: String,
    pub agent_id: String,
    pub status: ShiftStatus,
    pub attempt: i32,
    /// None until pre-flight has answered.
    pub gate: Option<ShiftGate>,
    /// Why a shift was refused or put off.
    pub gate_reason: Option<String>,
    /// What the shift returned, or why it failed, waited or was cancelled.
    #[serde(default)]
    pub outcome: Value,
    pub wait_key: Option<String>,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    /// The wakes it answered, oldest first. A deferred shift shows none:
    /// they moved to the next.
    pub wakes: Vec<WakeRecord>,
}

words! {
    /// Whether a part of the server is well.
    PartStatus {
        Ok,
        Down,
        /// Not started with the server, or a worker that has not run yet.
        #[serde(rename = "not set up")]
        NotSetUp,
    }
}

/// A part of the server, as `health_parts` shows it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Part {
    pub name: String,
    pub status: PartStatus,
    pub detail: String,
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
    /// What they may do: `admin`, `operator` or `viewer` (RFC 0061).
    /// Empty from a server older than roles.
    #[serde(default)]
    pub role: String,
    /// When they were removed from the project, if they were.
    #[serde(default)]
    pub removed_at: Option<DateTime<Utc>>,
}

/// The signed-in person, their role and the scopes it holds.
#[derive(Clone, Debug, Deserialize)]
pub struct Me {
    pub person: Person,
    pub role: String,
    pub scopes: Vec<String>,
}

/// A person invited, with the one-time invite, `fi_...`, shown only now.
#[derive(Clone, Debug, Deserialize)]
pub struct Invited {
    pub person: Person,
    pub invite: String,
    /// The whole link, at the server's own address: a sign-in link's
    /// answer only.
    #[serde(default)]
    pub link: Option<String>,
    pub expires_at: DateTime<Utc>,
}

/// A passkey ceremony started: its id, and the options the browser takes.
#[derive(Clone, Debug, Deserialize)]
pub struct Ceremony {
    pub ceremony: String,
    pub options: Value,
}

/// What a person confirmed with their passkey (RFC 0011).
#[derive(Clone, Debug, Deserialize)]
pub struct Confirmed {
    pub person_id: String,
    pub what: String,
    pub confirmed_at: DateTime<Utc>,
}

/// A person signed in, with their session, `fs_...`, shown only now.
#[derive(Clone, Debug, Deserialize)]
pub struct SignedIn {
    pub person: Person,
    pub session: String,
    /// With a person's first passkey, ten codes to sign in without one,
    /// shown only now; empty otherwise.
    #[serde(default)]
    pub recovery_codes: Vec<String>,
}

/// What signing in with a recovery code gives.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Recovered {
    pub person: Person,
    pub session: String,
    /// The codes the person has left.
    pub left: i64,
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
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct NewMember {
    /// The id the application chose, a UUID; none for a new one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub kind: MemberKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub person_id: Option<String>,
    #[serde(flatten)]
    pub place: Place,
}

impl NewMember {
    /// With the id the application chose, so a copy it keeps can use the
    /// same one.
    pub fn with_id(mut self, id: &str) -> NewMember {
        self.id = Some(id.to_string());
        self
    }

    /// An agent called `name`, placed nowhere yet.
    pub fn agent(name: &str) -> NewMember {
        NewMember {
            id: None,
            kind: MemberKind::Agent,
            person_id: None,
            place: Place {
                name: name.to_string(),
                ..Place::default()
            },
        }
    }

    /// A person who has joined the project, by their id.
    pub fn person(person_id: &str, name: &str) -> NewMember {
        NewMember {
            id: None,
            kind: MemberKind::Person,
            person_id: Some(person_id.to_string()),
            place: Place {
                name: name.to_string(),
                ..Place::default()
            },
        }
    }

    /// The same member, in group `id`.
    pub fn in_group(mut self, id: &str) -> NewMember {
        self.place.group_id = Some(id.to_string());
        self
    }
}

/// A person or an agent in the project.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Member {
    pub id: String,
    pub kind: MemberKind,
    pub person_id: Option<String>,
    #[serde(flatten)]
    pub place: Place,
    pub status: MemberStatus,
    pub created_at: DateTime<Utc>,
}

/// A tool in the project's catalog.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Tool {
    pub name: String,
    pub kind: ToolKind,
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
    /// It sends something out of the project, as posting or emailing does:
    /// a run that read outside content may not call it unasked (RFC 0050):
    /// refused, or an approval request marked untrusted when it needs approval. Set by
    /// the application for a webhook tool; a connector action sends when
    /// it can write, whatever is sent.
    #[serde(default)]
    pub sends: bool,
    /// How long an approval request of it waits; 0 sends the server's default.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub approval_hours: i64,
    /// How its approval requests are decided, as the server answers it; never
    /// sent, as only a person changes it
    /// ([`Client::start_decide_with`](crate::Client::start_decide_with)).
    #[serde(default, skip_serializing)]
    pub decide_with: Option<DecideWith>,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

impl Tool {
    /// A connector's action, such as `web.search`: its description, schema
    /// and `outside` come from the connector's manifest.
    pub fn connector(action: &str) -> Tool {
        Tool::new(action, ToolKind::Connector)
    }

    /// The application's own action, posted to `url`, signed.
    pub fn webhook(name: &str, url: &str) -> Tool {
        Tool {
            url: url.to_string(),
            ..Tool::new(name, ToolKind::Webhook)
        }
    }

    fn new(name: &str, kind: ToolKind) -> Tool {
        Tool {
            name: name.to_string(),
            kind,
            description: String::new(),
            outside: false,
            input_schema: Value::Null,
            url: String::new(),
            needs_approval: false,
            sends: false,
            approval_hours: 0,
            decide_with: None,
        }
    }

    pub fn description(mut self, text: &str) -> Tool {
        self.description = text.to_string();
        self
    }

    /// The JSON Schema its arguments must fit, an object's.
    pub fn input_schema(mut self, schema: Value) -> Tool {
        self.input_schema = schema;
        self
    }

    /// It sends something out of the project: a run that read outside
    /// content may not call it (RFC 0050).
    pub fn sends(mut self) -> Tool {
        self.sends = true;
        self
    }

    /// Each call waits as an approval request until a person approves it, for at
    /// most `hours` before it expires.
    pub fn needs_approval(mut self, hours: i64) -> Tool {
        self.needs_approval = true;
        self.approval_hours = hours;
        self
    }
}

/// A provider profile: an agent-workspace service agents run through.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    /// Given by the server; set it to a UUID when creating one to choose
    /// it, so a copy the application keeps can use the same.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub name: String,
    pub kind: String,
    pub service_url: String,
    /// The variable the server reads the service's key from.
    pub key_env: String,
    /// The service's upstream profile its runs use (agent-workspace RFC
    /// 0010); empty for the service's default.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub upstream: String,
    /// Every sandbox host its runs may go to, `service_url` first
    /// (RFC 0062); empty when written leaves `service_url` alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    /// The models to offer an agent, the first for a new agent; empty when
    /// changing a profile keeps those it has.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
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
    /// How hard its model thinks: low, medium, high, xhigh or max. None
    /// leaves it to the harness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// `off` keeps nothing between its runs; None or `on` is the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<String>,
    /// The daily pass's approval requests made from nothing outside are carried
    /// out at once instead of waiting for a person (RFC 0034 step 4).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub memory_auto: bool,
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
    /// Tools it may call only with a person's approval, whatever the
    /// project allows: an agent's policy only tightens.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ask_first: Vec<String>,
    /// The skills it may load (RFC 0040): folders of the project's files
    /// under `Skills/`, by name, given to each of its runs read-only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    /// Where its subagents come from (RFC 0067): `server`, `harness` or
    /// `off`; none is `harness` on a harness with its own, else `off`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagents: Option<String>,
    /// How many of one run's subagents may be going at once, 1 to 10;
    /// none is 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_subagents: Option<i32>,
    /// What it is for, in one line, for the agents that may hand it work
    /// (RFC 0068). None, it cannot be a helper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// The agents it may hand work to, by id (RFC 0068), with `subagents:
    /// server`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub helpers: Vec<String>,
    /// The minutes of quiet a sandbox is kept after a run, 0 to 30, for
    /// the next run of the same thread (RFC 0069); none is 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warm: Option<i32>,
    /// Which threads `warm` applies to: `conversations`, `trees` or both;
    /// none is conversations alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warm_for: Option<Vec<String>>,
    /// The canvas catalog its runs show answers on, such as `results/v2`
    /// (RFC 0074); `on` is saved as the newest. None, or `off`, is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<String>,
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
    pub status: RunStatus,
    /// How it ended, once it has.
    pub outcome: Option<Outcome>,
    /// Why it was blocked or cancelled, in words.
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
    /// The lane it was queued on: runs on one lane run one at a time.
    #[serde(default)]
    pub lane: Option<String>,
    /// Why a queued run has not started, while it waits: [`WAITING_FOR_LANE`]
    /// while the run before it on its lane is still going, or the limit
    /// that is full, such as `agent:<id> 3 of 3`, `profile:<id> 1 of 1`
    /// or `machine 4 of 4` (the machine is short of memory).
    #[serde(default)]
    pub waiting_for: Option<String>,
    /// Its own time limit in minutes, when it was asked for with one
    /// (RFC 0039); none when its agent's applied.
    #[serde(default)]
    pub run_minutes: Option<i64>,
    /// The run that started it, when it is a child (RFC 0041).
    #[serde(default)]
    pub parent_run_id: Option<String>,
    /// What it and every run below it have cost so far.
    #[serde(default)]
    pub tree_cost_usd: f64,
    /// The tools it was given, fewer than its agent's (RFC 0043).
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    /// The skills it was given, fewer than its agent's (RFC 0043).
    #[serde(default)]
    pub skills: Option<Vec<String>>,
    /// The sandbox host its session is on (RFC 0062).
    #[serde(default)]
    pub host: Option<String>,
    /// Whether its parent's agent started it with `subagent_run`
    /// (RFC 0067).
    #[serde(default)]
    pub subagent: bool,
    /// The run whose sandbox it took, kept warm for it (RFC 0069).
    #[serde(default)]
    pub warm_from: Option<String>,
}

/// What a queued run waits for while the run before it on its lane is
/// still going.
pub const WAITING_FOR_LANE: &str = "lane";

/// The key the server holds every run under while the machine is short of
/// memory.
pub const MACHINE_KEY: &str = "machine";

/// The key every run through a provider profile falls under.
pub fn profile_key(profile_id: &str) -> String {
    format!("profile:{profile_id}")
}

/// A limit the project has set: at most `max_concurrent` of its runs at
/// once under `key`, `running` of them going now.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Limit {
    pub key: String,
    pub max_concurrent: i32,
    pub running: i64,
}

/// A run that ended elsewhere, for [`crate::Client::import_run`]: kept
/// under its own id and times, with its ledger entries and tool calls.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PastRun {
    pub id: String,
    pub agent_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<i64>,
    pub task: String,
    pub outcome: Outcome,
    pub reason: String,
    pub answer: String,
    pub budget_usd: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub labels: Vec<String>,
    /// Who asked for it, as the application named them.
    pub created_by: Actor,
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    pub ended_at: DateTime<Utc>,
    pub ledger: Vec<PastLedgerEntry>,
    pub tool_calls: Vec<PastToolCall>,
}

/// One metered model reply of a past run.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PastLedgerEntry {
    /// Its place in the run's session, unique in the run.
    pub seq: i64,
    pub model: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub cost_usd: f64,
    pub notional: bool,
    pub price_unknown: bool,
    pub occurred_at: DateTime<Utc>,
}

/// One tool call of a past run, made or refused.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PastToolCall {
    pub tool: String,
    pub arguments: Value,
    pub result: Option<Value>,
    /// The rule or check that refused it, for a call refused.
    pub refused_by: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// A schedule to set: an agent woken at the times a cron line gives.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct NewSchedule {
    pub agent_id: String,
    /// Five fields: minute, hour, day of month, month, day of week.
    pub cron: String,
    pub time_zone: String,
    /// The task each tick asks for; empty when it prepares.
    #[serde(default)]
    pub task: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub prepare: bool,
    #[serde(default)]
    pub data: Value,
}

/// A schedule, as kept.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Schedule {
    pub key: String,
    #[serde(flatten)]
    pub schedule: NewSchedule,
    pub set_at: DateTime<Utc>,
    /// When it next wakes its agent; `None` once it has ended.
    #[serde(default)]
    pub next_at: Option<DateTime<Utc>>,
}

/// A timer to set: an agent woken once, at a time (RFC 0038).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct NewTimer {
    pub agent_id: String,
    /// When; a time already past wakes the agent now.
    pub at: DateTime<Utc>,
    /// What the agent is to do; empty when it prepares.
    #[serde(default)]
    pub task: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub prepare: bool,
    #[serde(default)]
    pub data: Value,
}

impl NewTimer {
    pub fn new(agent_id: &str, at: DateTime<Utc>, task: &str) -> NewTimer {
        NewTimer {
            agent_id: agent_id.to_string(),
            at,
            task: task.to_string(),
            ..NewTimer::default()
        }
    }

    pub fn label(mut self, label: &str) -> NewTimer {
        self.labels.push(label.to_string());
        self
    }
}

/// A timer that has not come yet.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Timer {
    pub key: String,
    #[serde(flatten)]
    pub timer: NewTimer,
    pub set_at: DateTime<Utc>,
}

/// A wait to set: an agent woken when a signal comes, or at its timeout
/// (RFC 0038).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct NewWait {
    pub agent_id: String,
    /// What the agent is to do when the signal comes; the signal's data
    /// is added to it. Empty when it prepares.
    #[serde(default)]
    pub task: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub prepare: bool,
    #[serde(default)]
    pub data: Value,
    /// How long to wait; none waits until the signal comes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_seconds: Option<u64>,
    /// What the agent is to do if the timeout comes first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_task: Option<String>,
}

impl NewWait {
    pub fn new(agent_id: &str, task: &str) -> NewWait {
        NewWait {
            agent_id: agent_id.to_string(),
            task: task.to_string(),
            ..NewWait::default()
        }
    }

    pub fn label(mut self, label: &str) -> NewWait {
        self.labels.push(label.to_string());
        self
    }

    /// Waits at most `after`, then wakes the agent with `task`.
    pub fn timeout(mut self, after: std::time::Duration, task: &str) -> NewWait {
        self.timeout_seconds = Some(after.as_secs().max(1));
        self.timeout_task = Some(task.to_string());
        self
    }
}

words! {
    /// Whether a wait still waits, or what ended it.
    WaitStatus { Waiting, Signalled, TimedOut }
}

/// A wait, with how it stands.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Wait {
    pub key: String,
    #[serde(flatten)]
    pub wait: NewWait,
    pub status: WaitStatus,
    pub set_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
}

/// When woken work may start, and what it may spend (RFC 0006).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WakeSettings {
    /// Off, every shift is refused.
    pub on: bool,
    pub time_zone: String,
    /// Local times such as `09:00`, both or neither: neither is every hour.
    pub from: Option<String>,
    pub to: Option<String>,
    /// 1 Monday to 7 Sunday.
    pub days: Vec<i16>,
    /// What runs labelled `woken` may spend in a UTC day and week.
    pub daily_cap_usd: Option<f64>,
    pub weekly_cap_usd: Option<f64>,
}

/// How many sandboxes the project keeps warm at once (RFC 0069).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WarmSettings {
    /// 0 keeps none.
    pub max_warm: i32,
}

/// How long canvases are kept (RFC 0074).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct CanvasSettings {
    /// A canvas older than this many days is deleted with its questions
    /// and answers; none keeps it as long as its run.
    pub canvas_days: Option<i32>,
}

/// A sandbox kept after a run for the next run of the same agent and
/// thread (RFC 0069).
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct WarmSandbox {
    pub id: String,
    pub agent_id: String,
    /// `thread:<name>` for a conversation, `lane:<lane>` for a tree.
    pub thread: String,
    /// The run that last had it, or has it now when `busy`.
    pub last_run_id: String,
    pub host: String,
    pub busy: bool,
    pub turns: i32,
    /// Whether a run in it read outside content.
    pub outside: bool,
    /// When it ends with no run.
    pub ends_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

#[derive(Deserialize)]
pub(crate) struct WarmSandboxList {
    pub warm_sandboxes: Vec<WarmSandbox>,
}

/// A hold in force: a reason no run starts.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Hold {
    pub id: String,
    pub kind: HoldKind,
    pub group_id: Option<String>,
    pub reason: String,
    pub set_at: DateTime<Utc>,
    pub set_by: Actor,
}

/// A hold to set, with a sentence saying why.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct NewHold {
    pub kind: HoldKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    pub reason: String,
}

impl NewHold {
    /// The kill switch: every run of the project stops, and none starts.
    pub fn stop_all(reason: &str) -> NewHold {
        NewHold {
            kind: HoldKind::StopAll,
            group_id: None,
            reason: reason.to_string(),
        }
    }

    /// Group `id` and the groups under it start no run.
    pub fn pause_group(id: &str, reason: &str) -> NewHold {
        NewHold {
            kind: HoldKind::Paused,
            group_id: Some(id.to_string()),
            reason: reason.to_string(),
        }
    }
}

/// A tool call waiting for a person.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Approval {
    pub id: String,
    /// The run that requested it; none when an application did.
    #[serde(default)]
    pub run_id: Option<String>,
    /// The agent that requested it; none when an application did.
    #[serde(default)]
    pub agent_id: Option<String>,
    /// Who requested it: an `agent`, or the `key` of an application.
    pub requested_by: Actor,
    pub tool: String,
    pub arguments: Value,
    /// The run had read something from outside before it requested this.
    pub untrusted: bool,
    pub status: ApprovalStatus,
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

/// A wish to hear of one kind of event on a connection (RFC 0028).
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct EventSubscription {
    pub id: String,
    pub connection: String,
    /// `email.received`, `sheet.row_added`, `issue.opened` or
    /// `webhook.received`.
    pub kind: String,
    /// What narrows the kind, such as a sheet's id and range.
    pub config: Value,
    pub every_seconds: u32,
    pub last_polled_at: Option<DateTime<Utc>>,
    /// Polls that failed in a row.
    pub failures: u32,
    /// Why the last poll failed or was held back; empty after one works.
    pub last_error: String,
    pub created_at: DateTime<Utc>,
    /// A webhook subscription's address, such as `/v1/hooks/afh_...`:
    /// present only in the answer that made it, as the server keeps its
    /// hash alone.
    #[serde(default)]
    pub hook_path: Option<String>,
}

/// A subscription to ask for. `config` is a sheet's `spreadsheet_id` and
/// `range`; the other kinds take none.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct NewEventSubscription {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub every_seconds: Option<u32>,
}

impl NewEventSubscription {
    /// A subscription to `kind`, polled as often as the server's default.
    pub fn new(kind: &str) -> NewEventSubscription {
        NewEventSubscription {
            kind: kind.to_string(),
            config: None,
            every_seconds: None,
        }
    }

    /// Narrows it, as a sheet's range is.
    pub fn config(mut self, config: Value) -> NewEventSubscription {
        self.config = Some(config);
        self
    }

    /// Polls every `seconds` (at least 30).
    pub fn every_seconds(mut self, seconds: u32) -> NewEventSubscription {
        self.every_seconds = Some(seconds);
        self
    }
}

/// One thing that happened on a connection.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ConnectionEvent {
    /// Read on from here: pass it as `after`.
    pub cursor: String,
    pub subscription: String,
    pub connection: String,
    pub kind: String,
    /// The thing's own id: a message's, an issue's, a row's number.
    pub key: String,
    /// When the server stored it.
    pub at: DateTime<Utc>,
    /// The details, as the kind has them.
    pub data: Value,
}

/// A page of a connection's events and where to read on from.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ConnectionEvents {
    pub events: Vec<ConnectionEvent>,
    /// Keep it and ask `after = next` again.
    pub next: String,
}

/// What a dry run of an application's call answers (RFC 0027): the call was
/// checked in full and nothing was done.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DryRun {
    pub dry_run: bool,
    /// The manifest's name of the action, such as `gmail.send`.
    pub action: String,
    pub input: Value,
    /// `read`, `write` or `destructive`.
    pub level: String,
    /// What it would do, in one sentence.
    pub would: String,
}

/// A connector's manifest, and whether the project has set each key.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Connector {
    pub name: String,
    pub title: String,
    /// What kind of service it is, such as `documents`; empty when its
    /// manifest says none.
    #[serde(default)]
    pub category: String,
    pub hosts: Vec<String>,
    pub actions: Vec<ConnectorAction>,
    pub limits: Limits,
    pub secrets: Vec<SecretState>,
    /// Any one of its keys is enough, the first set being used.
    pub one_key: bool,
    /// What it needs that is not a secret, with the project's values.
    pub settings: Vec<ConnectorSetting>,
    /// It signs in with OAuth 2 on the service's own page, so its one key
    /// is the tokens that gives; otherwise a person gives its keys.
    #[serde(default)]
    pub signs_in: bool,
}

/// A connector's setting, and its value in the project.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ConnectorSetting {
    pub name: String,
    pub description: String,
    pub required: bool,
    pub default: Option<String>,
    /// It says where the key is sent, so only a person may set it.
    #[serde(default)]
    pub sends_key: bool,
    /// It keeps actions to a place, such as Google Drive's folder, so
    /// only a person may change it.
    #[serde(default)]
    pub guards: bool,
    pub value: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ConnectorAction {
    pub name: String,
    /// What it does, in words for people.
    #[serde(default)]
    pub about: String,
    pub description: String,
    /// `read`, `write` or `destructive` (RFC 0013).
    #[serde(default)]
    pub level: String,
    pub input_schema: Value,
    pub outside: bool,
    pub needs_approval: bool,
    /// It uses the connector's key; one that does not needs no grant.
    pub uses_key: bool,
    /// It reaches people outside the project and cannot be taken back
    /// (RFC 0057).
    #[serde(default)]
    pub public: bool,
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

/// A connector set up in the project under a name (RFC 0009): its keys
/// and settings are its own, and its actions are the tools in `tools`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Connection {
    pub name: String,
    pub connector: String,
    pub title: String,
    /// Its connector's kind of service, such as `documents`.
    #[serde(default)]
    pub category: String,
    /// The tools its actions are, named `<connection>.<verb>`.
    pub tools: Vec<String>,
    pub secrets: Vec<SecretState>,
    pub settings: Vec<ConnectorSetting>,
    /// The actions applications may call with their keys; a person sets
    /// them, and there are none at first.
    pub application_actions: Vec<String>,
    /// Those of them that need a person's approval: an application only
    /// requests approval for them (RFC 0027), and a person decides.
    #[serde(default)]
    pub application_needs_approval: Vec<String>,
    /// Its actions as tools, each with what it can do.
    #[serde(default)]
    pub actions: Vec<ConnectionAction>,
    /// It signs in with OAuth 2 on the service's own page, so its one key
    /// is the tokens that gives; otherwise a person gives its keys.
    #[serde(default)]
    pub signs_in: bool,
    /// Its sign-in stopped working, until a person signs in again
    /// (RFC 0016).
    #[serde(default)]
    pub sign_in_lapsed: Option<SignInLapsed>,
    /// The connection whose keys it uses, such as the first Drive folder's
    /// sign-in for a second folder (RFC 0017); `None` when its own.
    #[serde(default)]
    pub keys_from: Option<String>,
}

/// What making a connection's place made (RFC 0017): the settings made,
/// none when it had them, and all its settings now.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Made {
    pub connection: String,
    pub made: std::collections::BTreeMap<String, String>,
    pub settings: std::collections::BTreeMap<String, String>,
}

/// A sign-in that stopped working: what the service or the broker said,
/// and since when.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct SignInLapsed {
    pub why: String,
    pub since: String,
}

/// A connection's limits on calls (RFC 0016): one run's, and a day's for
/// the whole project; `set` once a person set them.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ConnectionLimits {
    pub per_run: i32,
    pub per_day: i32,
    #[serde(default)]
    pub set: bool,
}

/// One action of a connection, as a tool (RFC 0013).
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ConnectionAction {
    /// `<connection>.<verb>`.
    pub tool: String,
    /// What it does, in words for people.
    pub about: String,
    /// `read`, `write` or `destructive`.
    pub level: String,
    /// A call always waits for a person's approval.
    pub ask_first: bool,
    /// Its answers are text from strangers.
    pub outside: bool,
    /// It reaches people outside the project and cannot be taken back
    /// (RFC 0057).
    #[serde(default)]
    pub public: bool,
}

/// The project's connections, and the broker's store.
#[derive(Clone, Debug, Deserialize)]
pub struct Connections {
    pub connections: Vec<Connection>,
    pub store: Store,
}

/// Whose registered app a provider's sign-in uses: the project's own,
/// set by a person, or the application's, given with its key.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AppSource {
    Own,
    Application,
}

impl AppSource {
    pub fn as_str(self) -> &'static str {
        match self {
            AppSource::Own => "own",
            AppSource::Application => "application",
        }
    }
}

/// An app registered with a provider that people sign in to.
#[derive(Clone, Serialize, PartialEq)]
pub struct SignInApp {
    pub client_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
}

impl std::fmt::Debug for SignInApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignInApp")
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}

/// A provider people sign in to, its connectors, and which of its apps
/// the project has.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct SignInApps {
    pub provider: String,
    pub title: String,
    pub connectors: Vec<String>,
    pub own: bool,
    pub application: bool,
    /// The one a sign-in uses: the project's own when it has one.
    pub using: Option<AppSource>,
}

/// An MCP server to add as a connection.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct NewMcpServer {
    pub name: String,
    pub url: String,
    pub title: String,
    pub category: String,
    /// The name its sign-in page shows the application by.
    pub client_name: String,
}

/// An MCP server of the project, and the tools it last listed.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct McpServer {
    pub name: String,
    pub url: String,
    pub title: String,
    pub category: String,
    pub client_name: String,
    pub signed_in: bool,
    /// The hosts whose addresses an agent may be told after a person
    /// approves a call of its tools (RFC 0073).
    #[serde(default)]
    pub fact_hosts: Vec<String>,
    pub tools: Vec<McpTool>,
    /// Its sign-in stopped working (RFC 0016).
    #[serde(default)]
    pub sign_in_lapsed: Option<SignInLapsed>,
    /// When it is a program on this machine (RFC 0018).
    #[serde(default)]
    pub program: Option<McpProgram>,
}

/// An MCP server that is a program on this machine (RFC 0018): the names
/// of its environment, never their values.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct McpProgram {
    pub command: Vec<String>,
    #[serde(default)]
    pub env: Vec<String>,
    #[serde(default)]
    pub read: Vec<String>,
    #[serde(default)]
    pub change: Vec<String>,
    #[serde(default)]
    pub network: bool,
}

/// A program to add as an MCP server: its environment's values may be
/// keys, so it is never printed.
#[derive(Clone, Serialize, PartialEq)]
pub struct NewMcpProgram {
    pub name: String,
    pub title: String,
    pub category: String,
    pub command: Vec<String>,
    pub env: std::collections::BTreeMap<String, String>,
    pub read: Vec<String>,
    pub change: Vec<String>,
    pub network: bool,
}

impl std::fmt::Debug for NewMcpProgram {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewMcpProgram")
            .field("name", &self.name)
            .field("command", &self.command)
            .field("env", &self.env.keys().collect::<Vec<_>>())
            .field("read", &self.read)
            .field("change", &self.change)
            .field("network", &self.network)
            .finish()
    }
}

/// A program added: how many tools it listed, or why it could not.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct McpProgramAdded {
    pub name: String,
    pub title: String,
    pub program: McpProgram,
    pub tools: i64,
    pub tools_error: Option<String>,
}

/// One of an MCP server's tools.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct McpTool {
    /// The name agents are given it by: `<server>.<verb>`.
    pub name: String,
    /// The server's own name for it.
    pub tool: String,
    pub title: Option<String>,
    pub description: String,
    /// `read`, `write` or `destructive`.
    pub level: String,
    /// In the catalog, so agents given it may use it.
    pub on: bool,
}

/// What came of trying a key against its service.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Checked {
    pub ok: bool,
    pub message: String,
}

/// A budget to set: what may be spent in each period.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct NewBudget {
    #[serde(flatten)]
    pub scope: Scope,
    pub period: Period,
    pub limit_usd: f64,
}

/// A budget, with what it has spent in its period.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Budget {
    pub id: String,
    #[serde(flatten)]
    pub scope: Scope,
    pub period: Period,
    pub limit_usd: f64,
    pub spent_usd: f64,
    pub period_start: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

/// A project's totals over its last days, by UTC day (`YYYY-MM-DD`) and
/// agent.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Insights {
    /// The first day counted.
    pub from: String,
    /// Today, the last day counted.
    pub to: String,
    pub days: u32,
    pub spend: Vec<DaySpend>,
    pub runs: Vec<DayRuns>,
    pub run_times: Vec<RunTime>,
    pub decisions: Vec<DayDecisions>,
    /// Tool calls that ran, and those that failed, by day and tool.
    #[serde(default)]
    pub tool_calls: Vec<DayToolCalls>,
    /// Tool calls refused, by day, tool and what refused them.
    #[serde(default)]
    pub refused_calls: Vec<DayRefusedCalls>,
}

/// What one agent spent in one day, notional costs left out.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DaySpend {
    pub day: String,
    /// Empty for spend no agent is named on.
    pub agent_id: String,
    pub usd: f64,
}

/// How many of one agent's runs, asked for in one day, ended one way.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DayRuns {
    pub day: String,
    pub agent_id: String,
    /// The outcome, such as `done`, or `queued` or `running` while not
    /// ended.
    pub outcome: String,
    pub count: u64,
}

/// How long one agent's runs took, among those that ended in the days.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct RunTime {
    pub agent_id: String,
    pub runs: u64,
    pub median_seconds: f64,
    pub p90_seconds: f64,
}

/// The approval requests decided one way in one day.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DayDecisions {
    pub day: String,
    /// `approved`, `declined` or `expired`.
    pub status: String,
    pub count: u64,
    pub median_wait_seconds: f64,
    pub waited_over_an_hour: u64,
    /// How many waited more than a day.
    #[serde(default)]
    pub waited_over_a_day: u64,
}

/// How many calls of one tool ran in one day, and how many failed.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DayToolCalls {
    pub day: String,
    pub tool: String,
    /// The connection a connector's tool is called through; empty for any
    /// other tool.
    pub connection: String,
    pub calls: u64,
    pub failed: u64,
}

/// How many calls of one tool were refused in one day, and by what.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DayRefusedCalls {
    pub day: String,
    pub tool: String,
    pub connection: String,
    /// `guardrail`, `connection_limits` or `outside_content`.
    pub reason: String,
    /// The guardrail's rule; empty for the other reasons.
    pub rule: String,
    pub count: u64,
}

/// One message on a person's feed: a notification, or a digest of several.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct FeedMessage {
    /// The cursor: pass the last one read as `after`.
    pub id: i64,
    pub digest: bool,
    pub severity: Severity,
    pub title: String,
    pub body: String,
    pub link: Option<String>,
    /// The notifications it carries, to mark seen.
    pub notifications: Vec<i64>,
    pub sent_at: DateTime<Utc>,
}

/// A page of a person's feed, and the cursor to read on from.
#[derive(Clone, Debug, Deserialize)]
pub struct Feed {
    pub messages: Vec<FeedMessage>,
    pub cursor: i64,
}

words! {
    /// Where an escalation is.
    EscalationStatus { Open, Ended }
}

words! {
    /// What one step of an escalation did.
    StepOutcome {
        /// An agent was woken to act on it.
        Woken,
        /// People were told on their feeds.
        Told,
        /// Its target could not act; the step's detail says why.
        Skipped,
    }
}

/// Who a policy's step tells. On the wire, `{"kind": "group_lead"}` and
/// the like.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Target {
    /// One member, an agent or a person.
    Member { member_id: String },
    /// The lead of the group whose work it is.
    GroupLead,
    /// The member the group's lead answers to.
    LeadManager,
    /// The member the stuck member answers to.
    Manager,
    /// The people among the members of a grade at or above `level`; with
    /// none, the most senior such agent.
    GradeAtLeast { level: i64 },
    /// One person, or with none named every person of the project; urgent
    /// is told at once, at night too.
    Person {
        #[serde(default)]
        person_id: Option<String>,
        #[serde(default)]
        urgent: bool,
    },
}

/// One step of a policy.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PolicyStep {
    pub target: Target,
    /// How long the target has to act; the last step may have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub act_within_hours: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct EscalationPolicy {
    pub name: String,
    pub steps: Vec<PolicyStep>,
    /// How many times it starts again from the first step.
    #[serde(default)]
    pub repeats: i64,
}

/// Which policy an escalation follows: the first rule matching its kind
/// and group.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct EscalationRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    pub policy: String,
}

/// A project's policies, rules and default.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct EscalationPolicies {
    pub policies: Vec<EscalationPolicy>,
    #[serde(default)]
    pub rules: Vec<EscalationRule>,
    pub default: String,
}

/// When the server's own kinds are stuck.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct EscalationLimits {
    /// An agent's runs ending in error in a row.
    pub errors: i64,
    /// Hours an approval request may wait.
    pub approval_hours: i64,
}

/// Something to tell the project's people, from the application.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct NewNotification {
    /// Lowercase words with dots and underscores, such as `budget.near`.
    pub kind: String,
    pub severity: Severity,
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Acknowledging the key clears every notification that carries it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Whom to tell: people of the project. Everyone when `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub people: Option<Vec<String>>,
}

impl NewNotification {
    pub fn new(kind: &str, severity: Severity, title: &str) -> NewNotification {
        NewNotification {
            kind: kind.to_string(),
            severity,
            title: title.to_string(),
            body: String::new(),
            link: None,
            key: None,
            people: None,
        }
    }

    pub fn body(mut self, body: &str) -> NewNotification {
        self.body = body.to_string();
        self
    }

    pub fn link(mut self, link: &str) -> NewNotification {
        self.link = Some(link.to_string());
        self
    }

    pub fn key(mut self, key: &str) -> NewNotification {
        self.key = Some(key.to_string());
        self
    }

    /// Tells only this person, a person of the project; call again to add
    /// more.
    pub fn to(mut self, person_id: &str) -> NewNotification {
        self.people
            .get_or_insert_with(Vec::new)
            .push(person_id.to_string());
        self
    }
}

/// One of a person's notifications.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Notification {
    pub id: i64,
    pub kind: String,
    pub severity: Severity,
    pub title: String,
    pub body: String,
    pub link: Option<String>,
    pub status: NotificationStatus,
    pub created_at: DateTime<Utc>,
    /// When it was seen, if it was.
    pub acknowledged_at: Option<DateTime<Utc>>,
}

/// A page of a person's notifications, newest first, and what is still unseen.
#[derive(Clone, Debug, Deserialize)]
pub struct NotificationList {
    pub notifications: Vec<Notification>,
    /// Not yet seen, suppressed ones left out.
    pub unacknowledged: i64,
    /// Of those, the urgent ones.
    pub urgent: i64,
}

/// When a person is told: their time zone, quiet hours and digest time.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct NotificationSettings {
    /// An IANA time zone, such as Europe/London.
    pub time_zone: String,
    /// Local `HH:MM` times, both or neither.
    pub quiet_from: Option<String>,
    pub quiet_to: Option<String>,
    /// Local `HH:MM`.
    pub digest_at: String,
}

/// Something of the application's that is stuck, to raise.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Stuck {
    pub kind: String,
    pub subject_kind: String,
    pub subject_id: String,
    pub title: String,
    pub reason: String,
    pub link: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    /// The agent whose work it is, never woken for its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub member_id: Option<String>,
}

impl Stuck {
    /// `kind` about `subject_id`, with a title and a reason a person reads.
    pub fn new(kind: &str, subject_id: &str, title: &str, reason: &str) -> Stuck {
        Stuck {
            kind: kind.to_string(),
            subject_kind: "application".into(),
            subject_id: subject_id.to_string(),
            title: title.to_string(),
            reason: reason.to_string(),
            ..Stuck::default()
        }
    }

    /// The group whose work it is, whose lead a policy may wake.
    pub fn in_group(mut self, id: &str) -> Stuck {
        self.group_id = Some(id.to_string());
        self
    }

    pub fn link(mut self, link: &str) -> Stuck {
        self.link = link.to_string();
        self
    }
}

/// One step an escalation took.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct EscalationStep {
    pub step: i64,
    pub round: i64,
    pub outcome: StepOutcome,
    pub target: Value,
    /// Who was woken or told, or why the step was passed over.
    pub detail: String,
    pub at: DateTime<Utc>,
}

/// Stuck work, stepped through its policy.
#[derive(Clone, Debug, Deserialize, PartialEq)]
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
    pub step: i64,
    pub round: i64,
    pub step_since: DateTime<Utc>,
    /// No step left: it stays with its last target.
    pub exhausted: bool,
    pub status: EscalationStatus,
    pub raised_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub ended_by: Option<Actor>,
    pub ended_why: String,
    /// The steps taken, when one escalation is read.
    #[serde(default)]
    pub steps: Option<Vec<EscalationStep>>,
}

/// What raising answered: the escalation, and whether it was new.
#[derive(Clone, Debug, Deserialize)]
pub struct Raised {
    pub raised: bool,
    pub escalation: Escalation,
}

words! {
    /// What a memory record is.
    MemoryKind {
        Fact,
        /// Something learned, such as from a review.
        Lesson,
        /// What the people an agent works for prefer.
        Preference,
        /// What happened in one run, written by the server when it ends.
        Episode,
    }
}

words! {
    /// Whether a memory record may be believed. The server or the
    /// application sets it, never the agent.
    Trust { Trusted, Untrusted }
}

words! {
    /// Where a record is shared to.
    ShareTo {
        /// The agent's own group.
        Group,
        /// The whole project.
        Project,
    }
}

words! {
    /// Which part of a memory pack a record was in.
    PackPart {
        /// The run's thread's recent episodes.
        Thread,
        /// What best fitted the task.
        Relevant,
    }
}

/// One record of an agent's memory, or of the shared memory.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct MemoryRecord {
    pub id: i64,
    /// Whose memory: `agent:<member id>`, `group:<group id>` or
    /// `project:<project id>`.
    pub scope: String,
    pub kind: MemoryKind,
    pub text: String,
    /// The thread an episode belongs to.
    pub thread: Option<String>,
    pub trust: Trust,
    /// Where it came from, such as `run:<id>`.
    pub source: Option<String>,
    pub version: i32,
    /// The record that corrected this one.
    pub replaced_by: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    /// How many times it was recalled or packed for a run.
    pub uses: i32,
    /// The record a shared one was copied from.
    pub promoted_from: Option<i64>,
    pub promoted_by: Option<String>,
}

/// One version of a record; its text is gone once it is forgotten.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct MemoryVersion {
    pub version: i32,
    pub text: Option<String>,
    pub trust: Trust,
    pub written_at: DateTime<Utc>,
    pub written_by: Option<String>,
}

/// A record with its versions, oldest first, and the similar records of
/// the project's other agents.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct MemoryRecordDetail {
    pub record: MemoryRecord,
    pub versions: Vec<MemoryVersion>,
    pub similar: Vec<MemoryRecord>,
}

/// What a run was given from memory.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct MemoryPack {
    pub tokens: i32,
    /// It held an untrusted record, so what the run wrote is untrusted.
    pub untrusted: bool,
    /// The text put in the run's prompt.
    pub text: String,
    pub records: Vec<MemoryPackRecord>,
}

/// One record of a pack, at the version the run was shown.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct MemoryPackRecord {
    pub part: PackPart,
    pub record_id: i64,
    pub version: i32,
    pub kind: MemoryKind,
    pub trust: Trust,
    /// Gone once the record was forgotten.
    pub text: Option<String>,
}

/// A record the application writes into an agent's memory, labelled as
/// it decides.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct NewMemoryRecord {
    pub kind: MemoryKind,
    pub text: String,
    pub trust: Trust,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// A record an agent kept elsewhere, for
/// [`crate::Client::import_memory`]: written when it was.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PastMemoryRecord {
    pub agent_id: String,
    #[serde(flatten)]
    pub record: NewMemoryRecord,
    pub written_at: DateTime<Utc>,
}

impl NewMemoryRecord {
    /// A record with no thread and no source.
    pub fn new(kind: MemoryKind, text: &str, trust: Trust) -> NewMemoryRecord {
        NewMemoryRecord {
            kind,
            text: text.to_string(),
            trust,
            thread: None,
            source: None,
        }
    }

    /// Where it came from, such as the review that taught it.
    pub fn source(mut self, source: &str) -> NewMemoryRecord {
        self.source = Some(source.to_string());
        self
    }
}

words! {
    /// Where delivery starts when an event endpoint is set.
    EventStart {
        /// With the next event.
        Now,
        /// With the project's first event: the whole chain.
        Beginning,
    }
}

/// Where the project's events are delivered, and how delivery stands.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct EventEndpoint {
    pub url: String,
    /// Prefixes of the actions delivered; none is every one.
    pub actions: Vec<String>,
    /// The last event delivered, or passed over by the prefixes.
    pub delivered_seq: i64,
    /// Batches refused in a row.
    pub failures: i32,
    pub next_attempt_at: DateTime<Utc>,
    /// Why the last batch was refused; empty once one is taken.
    pub last_error: String,
    pub last_delivered_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

/// An event endpoint to set.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct NewEventEndpoint {
    pub url: String,
    pub actions: Vec<String>,
    pub start: EventStart,
}

impl NewEventEndpoint {
    /// Every event from the next one on, to `url`.
    pub fn new(url: &str) -> NewEventEndpoint {
        NewEventEndpoint {
            url: url.to_string(),
            actions: Vec::new(),
            start: EventStart::Now,
        }
    }

    /// Only the actions starting with `prefix`, such as `run.`; may be
    /// given more than once.
    pub fn action(mut self, prefix: &str) -> NewEventEndpoint {
        self.actions.push(prefix.to_string());
        self
    }

    /// From the project's first event instead of the next.
    pub fn from_beginning(mut self) -> NewEventEndpoint {
        self.start = EventStart::Beginning;
        self
    }
}

/// What an event endpoint is sent: events of the audit chain, oldest
/// first. Check its signature with [`crate::webhook::verify`] before
/// reading it, and keep the highest `seq` taken: a batch may come twice.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct EventBatch {
    pub events: Vec<Event>,
}

/// A page of a run's session events, oldest first.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct RunEvents {
    pub events: Vec<RunEvent>,
    /// The `after` for the next page.
    pub next: i64,
}

/// One event of a run's session, as agent-workspace wrote it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct RunEvent {
    pub seq: i64,
    pub time: String,
    pub source: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub data: Option<Value>,
}

/// What a webhook tool is posted: one call of an agent's, to check with
/// [`crate::webhook::verify`] before reading it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct WebhookCall {
    pub tool: String,
    #[serde(default)]
    pub arguments: Value,
    pub run_id: String,
    pub agent_id: String,
    pub project_id: String,
    /// What a `require_source` guardrail matched the call to.
    #[serde(default)]
    pub sources: Vec<CallSource>,
}

/// An earlier result a call relies on: the guardrail that matched it, the
/// value matched, and the object in the result that holds it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct CallSource {
    pub rule: String,
    pub value: String,
    pub record: Value,
}

/// One of a person's open sessions, as a list shows it (RFC 0010).
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct SessionInfo {
    pub id: String,
    /// `passkey` or `device`.
    pub kind: String,
    /// A device session's name.
    pub name: Option<String>,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: DateTime<Utc>,
    /// Whether it is the session that asked.
    pub current: bool,
}

/// A device session just issued, with its token: shown once.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct IssuedSession {
    #[serde(flatten)]
    pub session: SessionInfo,
    pub token: String,
}

/// One of a person's passkeys, as a list shows it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct PasskeyInfo {
    pub id: String,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
}

/// A project's knowledge store (RFC 0020).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct KnowledgeStore {
    /// The folder connection it is kept in; none until a person sets it.
    pub place: Option<String>,
    pub files: i64,
    pub passages: i64,
    pub checked_at: Option<String>,
}

/// A part of the knowledge store an agent was given: a folder of it, or
/// `*` for all of it, read only or read and change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeArea {
    pub area: String,
    #[serde(default)]
    pub change: bool,
}

/// What a member may do in a folder of the project's files (RFC 0023),
/// each role holding the ones before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileRole {
    Read,
    Add,
    Change,
    Manage,
}

/// Who a folder is shared with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum FileMember {
    Agent {
        id: String,
    },
    /// A group of the organisation, its groups' members too.
    Group {
        id: String,
    },
    /// Every agent of the project.
    Everyone,
}

/// A member's role on a folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileShare {
    pub folder: String,
    pub member: FileMember,
    pub role: FileRole,
}

/// A folder's sharing: its own shares, and those it takes from above
/// unless it is restricted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileSharing {
    pub folder: String,
    pub restricted: bool,
    /// An agent's own folder: whose.
    pub owner: Option<String>,
    pub shares: Vec<FileShare>,
    pub inherited: Vec<FileShare>,
}

/// A folder inside one listed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileFolder {
    pub path: String,
    pub name: String,
    pub restricted: bool,
    pub owner: Option<String>,
    /// How many shares are made on it.
    pub shares: i64,
}

/// A file of a folder listed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub name: String,
    pub bytes: i64,
    /// Seconds since 1970.
    pub modified: i64,
    /// The agent that saved it, when one did.
    pub made_by: Option<String>,
    pub trust: String,
}

/// An agent's memory taken out (RFC 0034 step 5): its core notes and every
/// note, by its path inside its folder of notes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MemoryExport {
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub files: Vec<ExportedNote>,
}

/// One note taken out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportedNote {
    pub path: String,
    pub text: String,
}

/// An earlier copy of a text file (RFC 0034), named by when it was kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileVersion {
    pub version: String,
    pub kept_at: String,
    pub bytes: u64,
}

/// A file a person saved (RFC 0029): where it is, its size, and when it
/// was changed, in seconds since 1970.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedFile {
    pub path: String,
    pub bytes: u64,
    pub modified: u64,
}

/// What a folder holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileListing {
    pub folder: String,
    pub folders: Vec<FileFolder>,
    pub files: Vec<FileEntry>,
    /// Why the folder could not be asked what changed, when it could not.
    #[serde(default)]
    pub note: Option<String>,
}

/// A folder an agent reaches, and how: `own`, `agent`, `group` or
/// `everyone`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileReach {
    pub folder: String,
    pub role: FileRole,
    pub through: String,
    pub group: Option<String>,
}

/// An agent's core notes, and who last changed them.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CoreNotes {
    pub text: String,
    pub updated_at: Option<String>,
    pub updated_by: Option<Value>,
}

/// A file uploaded for an agent's next run (RFC 0022).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Upload {
    pub id: String,
    pub agent_id: String,
    pub name: String,
    /// Where it is kept in the project's files.
    pub path: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub bytes: i64,
    pub sha256: String,
    pub created_at: DateTime<Utc>,
    pub run_id: Option<String>,
}

/// A room where a person and agents of the project talk (RFC 0021).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Room {
    pub id: String,
    pub title: String,
    pub members: Vec<RoomMember>,
    pub posts: i64,
    /// Posts the person has not read.
    pub unread: i64,
    pub created_at: String,
    /// The agents answering in it now, each with its run.
    #[serde(default)]
    pub answering: Vec<RoomAnswering>,
    /// The agent answering first, if one was chosen (RFC 0032).
    #[serde(default)]
    pub lead_id: Option<String>,
}

/// An agent answering in a room now, and the run it answers in.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct RoomAnswering {
    pub agent_id: String,
    pub run_id: String,
}

/// A member of a room: a person or an agent.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct RoomMember {
    /// `person` or `agent`.
    pub kind: String,
    pub id: String,
    pub name: String,
}

/// A message in a room.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct RoomPost {
    pub id: String,
    /// `person`, `agent` or `other`.
    pub kind: String,
    pub member_id: String,
    pub name: String,
    pub text: String,
    pub at: String,
    /// Said by the server for the agent: why it is not answering, or that
    /// its answer failed.
    #[serde(default)]
    pub note: bool,
}

/// A request a team of agents carries to an approval request (RFC 0025).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Brief {
    pub id: String,
    pub title: String,
    pub request: String,
    pub lead: BriefMember,
    pub members: Vec<BriefMember>,
    /// `planning`, `working`, `waiting`, `proposed`, `done` or `stopped`.
    pub state: String,
    pub stopped_reason: String,
    /// While it waits on a person: the lead's question, or why it is stuck.
    #[serde(default)]
    pub waiting_for: String,
    pub budget_usd: f64,
    pub max_runs: i32,
    pub spent_usd: f64,
    pub runs: i64,
    /// The agents working on it now, each with its run.
    pub working: Vec<BriefWorking>,
    pub pieces: Vec<BriefPiece>,
    /// The lead's latest proposal, or empty.
    pub proposal: String,
    pub created_at: String,
    pub updated_at: String,
}

/// An agent of a brief.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct BriefMember {
    pub id: String,
    pub name: String,
}

/// An agent working on a brief now, and its run.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct BriefWorking {
    pub agent_id: String,
    pub run_id: String,
}

/// One piece of a brief's plan.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct BriefPiece {
    pub number: i32,
    pub title: String,
    pub assignee: BriefMember,
    pub done_when: String,
    /// `working`, `done` or `cannot`.
    pub state: String,
    pub result: String,
}

/// One thing that happened on a brief.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct BriefEntry {
    pub id: i64,
    /// `request`, `said`, `plan`, `assigned`, `result`, `cannot`, `asked`,
    /// `proposal`, `approved`, `returned`, `stopped` or `note`.
    pub kind: String,
    /// `person`, `agent` or `system`.
    pub by_kind: String,
    pub by_id: String,
    pub by_name: String,
    pub piece: Option<i32>,
    pub text: String,
    pub at: String,
}

/// What a person opens a brief with.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct NewBrief {
    pub title: String,
    pub request: String,
    pub lead_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_runs: Option<i32>,
}

/// One file of a skill to save to the library (RFC 0052): its path inside
/// the skill, and its words or its bytes in base64.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewSkillFile {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base64: Option<String>,
}

impl NewSkillFile {
    /// A text file.
    pub fn text(path: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            text: Some(text.into()),
            base64: None,
        }
    }
}

/// A connector of the project's own to save (RFC 0070): its connector
/// and provider files, as `fella connectors draft` writes them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NewProjectConnector {
    pub connector: String,
    pub provider: String,
    /// What the draft said to check.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Where it was drafted from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// What to draft a connector from: an API description, or a service's
/// domain the server looks up in the APIs.guru directory.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectConnectorDraftFrom {
    /// An OpenAPI 3 description, as JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<serde_json::Value>,
    /// A service's domain, such as `stripe.com`, in place of a description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// Which of the domain's APIs, when it lists several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Operation ids or tags to draft; every operation when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub only: Vec<String>,
    /// The service's address, when the description's is missing or not
    /// https.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

/// A drafted connector, not saved: its files, what to check, and what an
/// admin will read of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectConnectorDrafted {
    pub name: String,
    pub title: String,
    /// Where the description came from, when the server looked it up.
    #[serde(default)]
    pub source: Option<String>,
    pub connector: String,
    pub provider: String,
    pub notes: Vec<String>,
    pub hosts: Vec<String>,
    pub actions: Vec<ProjectConnectorAction>,
}

/// A version of a project's own connector.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectConnector {
    pub name: String,
    pub title: String,
    pub version: i32,
    /// The SHA-256 of its two files, which an approval names.
    pub digest: String,
    pub connector: String,
    pub provider: String,
    pub notes: Vec<String>,
    pub source: Option<String>,
    pub hosts: Vec<String>,
    pub actions: Vec<ProjectConnectorAction>,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub approved_by: Option<String>,
    pub approved_at: Option<DateTime<Utc>>,
}

/// One action of a project's connector, as an admin reads it before
/// approving.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectConnectorAction {
    pub name: String,
    pub about: String,
    /// `read`, `write` or `destructive`.
    pub level: String,
    /// It reaches people outside the project, and asks first.
    pub public: bool,
    /// Its answers carry text from strangers.
    pub outside: bool,
}

/// A project's own connector as it is listed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectConnectorListed {
    pub name: String,
    pub title: String,
    pub latest: i32,
    /// The approved version in use, if any.
    pub approved: Option<i32>,
    pub updated_at: DateTime<Utc>,
}

/// A skill to save to the library.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NewSkill {
    pub files: Vec<NewSkillFile>,
    /// Where it came from, the application's own note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The version it replaces, 0 for none; refused when it is not the
    /// current one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_version: Option<i32>,
}

/// One file of a saved version, without its bytes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkillFileInfo {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

/// A version of a skill in the library.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkillVersion {
    pub name: String,
    pub version: i32,
    pub files: Vec<SkillFileInfo>,
    pub source: Option<String>,
    pub created_at: DateTime<Utc>,
    /// True when the save made no version.
    pub unchanged: bool,
    /// The agents whose current settings name it (RFC 0064).
    #[serde(default)]
    pub agents: Vec<SkillAgent>,
}

/// An agent that names a skill in its current settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillAgent {
    pub id: String,
    pub name: String,
}

/// An archive a plugin comes from (RFC 0053).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginArchive {
    /// A `.tar.gz` over HTTPS, its files in one folder.
    pub url: String,
    /// `sha256:` over the files the plan reads, as recorded when checked.
    pub fingerprint: String,
    /// Folders of skills to pick, such as `skills/internal-comms`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// The release, three numbers, with `paths`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// A line saying what it is for, with `paths`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
}

/// Where a plugin comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginSource {
    Archive(PluginArchive),
    /// A repository at a tag, branch or commit; the newest release tag
    /// when `git_ref` is `None`.
    Git {
        url: String,
        #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
        git_ref: Option<String>,
        /// The folder holding the pack, when it is not at the top.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        /// Folders of skills in a repository that is no pack, or `.` for
        /// a skill at the top; checked out at `git_ref` or the default
        /// branch (RFC 0054).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        paths: Vec<String>,
    },
}

/// What a plan is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginOp {
    Install,
    Update,
    Remove,
}

/// A plan to ask for.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NewPluginPlan {
    pub op: PluginOp,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<PluginSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// That the application checked this plugin at this fingerprint.
    pub trusted: bool,
    /// For an install: library skills of the plugin's skill names, with
    /// its files exactly, become the plugin's in place of refusing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub take_over: bool,
}

/// What a plan does to one skill or MCP server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginPlanPart {
    pub name: String,
    /// `new`, `changed` or `removed`.
    pub change: String,
    /// For a skill, how many of its files change.
    #[serde(default)]
    pub files: Option<u64>,
    /// What it is for, as the pack says; empty for a removal.
    #[serde(default)]
    pub description: String,
    /// Whether it runs code on the machine.
    #[serde(default)]
    pub runs_code: bool,
}

/// What a plan would do, nothing written yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginPlan {
    pub id: String,
    /// Names exactly this change; give it to apply.
    pub fingerprint: String,
    pub op: PluginOp,
    pub name: String,
    pub pack: String,
    pub version: String,
    pub from_version: Option<String>,
    pub trusted: bool,
    pub skills: Vec<PluginPlanPart>,
    pub mcp_servers: Vec<PluginPlanPart>,
    pub notes: Vec<String>,
    /// What the release is read from: the archive's fingerprint, or
    /// `git:<commit>`; empty for a removal.
    #[serde(default)]
    pub source_fingerprint: String,
    /// What a scan of the release's files found (RFC 0056); none for a
    /// removal or a change of trust alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan: Option<PluginScan>,
    pub expires_at: DateTime<Utc>,
}

/// A scan of a plugin's files (RFC 0056): pattern checks, advice for a
/// person deciding whether to trust it. It can miss real problems and
/// flag harmless things.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginScan {
    /// The scanner and its version.
    pub scanner: String,
    /// How many files were read.
    pub files: usize,
    /// Findings worth reading before trusting it.
    pub checks: usize,
    /// Findings worth knowing.
    pub notes: usize,
    pub findings: Vec<PluginFinding>,
    /// Findings beyond those listed.
    #[serde(default)]
    pub more: usize,
    /// The libraries its dependency lists name at an exact version (RFC
    /// 0058), looked up in OSV when the server asks an OSV server.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub libraries: Vec<PluginLibrary>,
}

/// A library a plugin's dependency list names at an exact version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginLibrary {
    /// `PyPI`, `npm`, `crates.io` or `Go`.
    pub ecosystem: String,
    pub name: String,
    pub version: String,
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
}

/// One thing a scan found.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginFinding {
    /// `check` or `note`.
    pub level: String,
    /// `hidden_text`, `instruction`, `secret`, `risky_command`,
    /// `vulnerable_library`, `runs_code`, `encoded`, `address`,
    /// `libraries` or `not_read`.
    pub kind: String,
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    pub what: String,
}

/// An installed plugin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plugin {
    pub name: String,
    pub pack: String,
    pub version: String,
    pub source: PluginSource,
    /// The source's fingerprint as installed.
    pub fingerprint: String,
    pub trusted: bool,
    /// The library skills it brought.
    pub skills: Vec<String>,
    /// Its MCP servers, each waiting for a person to add it.
    #[serde(default)]
    pub servers: Vec<PluginServer>,
    pub installed_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What asking for a plan answered.
#[derive(Clone, Debug, PartialEq)]
pub enum PluginPlanned {
    Plan(PluginPlan),
    /// An update to the release installed: no plan, the plugin as it is.
    Unchanged(Plugin),
}

/// An MCP server a plugin brought, which a person adds as any MCP server
/// is added.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginServer {
    pub name: String,
    /// `http` for a remote server, `stdio` for a program.
    pub transport: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub command: Vec<String>,
    /// A program's environment variables, its secrets, by name.
    #[serde(default)]
    pub env: Vec<String>,
    /// A remote server's headers that carry a secret, by name.
    #[serde(default)]
    pub headers: Vec<String>,
    /// The MCP server a person added from it, once one did.
    pub added: Option<String>,
}

/// What applying a plan did.
#[derive(Clone, Debug, PartialEq)]
pub enum PluginApplied {
    /// The plugin as installed or updated now; `None` once removed.
    Done(Option<Plugin>),
    /// The source plans another change now: show this one and ask again.
    Changed(PluginPlan),
}

/// A skill the library holds now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LibrarySkill {
    pub name: String,
    pub version: i32,
    pub files: u64,
    pub bytes: u64,
    pub source: Option<String>,
    pub updated_at: DateTime<Utc>,
    /// What it is for, from its SKILL.md (RFC 0054).
    #[serde(default)]
    pub description: Option<String>,
    /// The installed plugin it belongs to (RFC 0054).
    #[serde(default)]
    pub plugin: Option<String>,
    /// The agents whose current settings name it (RFC 0064).
    #[serde(default)]
    pub agents: Vec<SkillAgent>,
}

/// One text file of a library skill (RFC 0054).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkillFileText {
    pub path: String,
    pub text: String,
}
