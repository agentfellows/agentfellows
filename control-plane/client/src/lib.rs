//! Rust client for `fella-server`'s `/v1` API: an agent system's runtime
//! behind one HTTP API. Every method is one request; each record is in
//! [`records`]. **Not ready for use:** the API will change before v0.1.0.
//!
//! ```no_run
//! # async fn example() -> Result<(), agentfellows_client::Error> {
//! use agentfellows_client::{Client, NewMember, NewRun, Outcome};
//!
//! let fella = Client::new("http://127.0.0.1:7080", "af_...")?;
//! let ada = fella.add_member(&NewMember::agent("Ada")).await?;
//! // ... her settings, with `revise_agent` ...
//! let run = fella
//!     .request_run(&NewRun::new(&ada.id, "Write a post about Rust.").label("story:42"))
//!     .await?;
//! if run.outcome == Some(Outcome::Blocked) {
//!     println!("held: {}", run.reason);
//! }
//! # Ok(())
//! # }
//! ```
//!
//! - **Retries:** a create sent again with the same idempotency key is done
//!   once: `fella.with_idempotency_key("hire-ada").add_member(&ada)`.
//! - **A person:** `fella.with_key(session)` acts as a signed-in person,
//!   for what only a person may do.
//! - **Webhook tools:** an application checks each call with
//!   [`webhook::verify`] before acting on it.

use std::fmt;
use std::time::Duration;

use reqwest::Method;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

pub mod records;
pub mod webhook;

pub use records::*;

/// The operations of `openapi.json` this client calls, by `operationId`.
/// A test keeps it the same as the description, with [`NOT_HERE`].
pub const OPERATIONS: &[&str] = &[
    "health",
    "openapi",
    "metrics",
    "getProject",
    "getProjectNotes",
    "setProjectNotes",
    "listKeys",
    "createKey",
    "revokeKey",
    "rotateKey",
    "listAudit",
    "verifyAudit",
    "listAuditAreas",
    "recordAuditEvents",
    "healthParts",
    "getRunPrompt",
    "listShifts",
    "listWakes",
    "listLimits",
    "setLimit",
    "removeLimit",
    "listPeople",
    "invitePerson",
    "startRegistration",
    "finishRegistration",
    "startSignIn",
    "finishSignIn",
    "signOut",
    "issueSession",
    "listSessions",
    "endSession",
    "listPasskeys",
    "removePasskey",
    "makeSignInLink",
    "startAddingPasskey",
    "finishAddingPasskey",
    "newRecoveryCodes",
    "recoverWithCode",
    "listGrades",
    "createGrade",
    "replaceGrade",
    "listRoles",
    "createRole",
    "replaceRole",
    "listGroups",
    "createGroup",
    "replaceGroup",
    "listMembers",
    "addMember",
    "moveMember",
    "setMemberStatus",
    "deleteMember",
    "listTools",
    "addTool",
    "replaceTool",
    "removePerson",
    "setPersonRole",
    "getMe",
    "removeTool",
    "signInConnection",
    "getConnectionLimits",
    "setConnectionLimits",
    "runAgUi",
    "listRunCanvases",
    "getRunCanvas",
    "answerRunCanvas",
    "listQuestions",
    "getCanvasSettings",
    "setCanvasSettings",
    "listMcpServers",
    "addMcpServer",
    "addMcpProgram",
    "removeMcpServer",
    "signInMcpServer",
    "putMcpServerSecret",
    "setMcpServerFactHosts",
    "refreshMcpTools",
    "listSignInApps",
    "setSignInApp",
    "removeSignInApp",
    "listProfiles",
    "createProfile",
    "changeProfile",
    "listTiers",
    "setTier",
    "listSkills",
    "getSkill",
    "getSkillFile",
    "saveSkill",
    "removeSkill",
    "listPlugins",
    "getPlugin",
    "scanPlugin",
    "planPlugin",
    "applyPluginPlan",
    "getAgent",
    "reviseAgent",
    "listRevisions",
    "restoreAgent",
    "listRuns",
    "listRunCommands",
    "requestRun",
    "getRun",
    "stopRun",
    "listHolds",
    "setHold",
    "clearHold",
    "listBudgets",
    "setBudget",
    "removeBudget",
    "getInsights",
    "getPolicy",
    "listCommandRules",
    "getSettings",
    "checkSettings",
    "startSettings",
    "finishSettings",
    "setPolicy",
    "newWebhookSecret",
    "listApprovals",
    "getApproval",
    "startDecision",
    "finishDecision",
    "decideApproval",
    "requirePasskey",
    "startDecideWith",
    "finishDecideWith",
    "startConfirm",
    "finishConfirm",
    "listConnectors",
    "setConnectorSettings",
    "putConnectorSecret",
    "removeConnectorSecret",
    "checkConnectorSecret",
    "listConnections",
    "addConnection",
    "listProjectConnectors",
    "addProjectConnector",
    "draftProjectConnector",
    "getProjectConnector",
    "saveProjectConnector",
    "removeProjectConnector",
    "approveProjectConnector",
    "removeConnection",
    "setConnectionSettings",
    "putConnectionSecret",
    "removeConnectionSecret",
    "checkConnectionSecret",
    "setApplicationActions",
    "callConnection",
    "listEventSubscriptions",
    "subscribeEvents",
    "unsubscribeEvents",
    "listConnectionEvents",
    "wakeAgent",
    "listEscalations",
    "raiseEscalation",
    "getEscalation",
    "endEscalation",
    "answerEscalation",
    "markEscalationSeen",
    "getEscalationPolicies",
    "setEscalationPolicies",
    "getEscalationLimits",
    "setEscalationLimits",
    "getMemorySettings",
    "setMemorySettings",
    "listSharedMemory",
    "forgetSharedMemory",
    "listAgentMemory",
    "writeAgentMemory",
    "getAgentMemory",
    "forgetAgentMemory",
    "relabelAgentMemory",
    "promoteAgentMemory",
    "exportAgentMemory",
    "importAgentMemory",
    "getRunMemory",
    "getRunEvents",
    "getRunOutput",
    "importRun",
    "importMemory",
    "getWakeSettings",
    "setWakeSettings",
    "listWarmSandboxes",
    "endWarmSandbox",
    "getWarmSettings",
    "setWarmSettings",
    "listSchedules",
    "getSchedule",
    "putSchedule",
    "removeSchedule",
    "listTimers",
    "getTimer",
    "putTimer",
    "removeTimer",
    "listWaits",
    "getWait",
    "putWait",
    "removeWait",
    "sendSignal",
    "getShiftHook",
    "setShiftHook",
    "removeShiftHook",
    "getEventEndpoint",
    "setEventEndpoint",
    "removeEventEndpoint",
    "notificationFeed",
    "listRooms",
    "openRoom",
    "getRoom",
    "setRoomLead",
    "addRoomAgent",
    "removeRoomAgent",
    "roomPosts",
    "sayInRoom",
    "listBriefs",
    "openBrief",
    "getBrief",
    "briefEntries",
    "sayOnBrief",
    "decideBrief",
    "stopBrief",
    "markNotificationSeen",
    "sendNotification",
    "acknowledgeNotifications",
    "listNotifications",
    "getNotificationSettings",
    "setNotificationSettings",
];

/// Operations an application does not call, and why.
pub const NOT_HERE: &[(&str, &str)] = &[
    (
        "relayMessages",
        "a sandbox host's agent-workspace calls the model there, with the host's own key",
    ),
    (
        "relayCountTokens",
        "a sandbox host's agent-workspace counts tokens there, with the host's own key",
    ),
    (
        "toolsMcp",
        "agents call their tools there, through agent-workspace, with their run's token",
    ),
    (
        "oauthCallback",
        "a person's browser arrives there from the service's page",
    ),
    (
        "receiveHook",
        "an outside system posts there, with the address as its only secret",
    ),
    (
        "getRunInput",
        "a run's session fetches its inputs there, with the run's own token",
    ),
    (
        "getRunSkillFile",
        "a run's session fetches its skills there, with the run's own token",
    ),
    (
        "makeConnection",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "getKnowledgeStore",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "setKnowledgePlace",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "rebuildKnowledge",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "getAgentKnowledgeAreas",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "setAgentKnowledgeAreas",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "getAgentCoreNotes",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "setAgentCoreNotes",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "listFiles",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "makeFileFolder",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "uploadFile",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "getFileText",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "saveFileText",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "listFileVersions",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "restoreFile",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "moveFile",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "getFileSharing",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "shareFiles",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "restrictFiles",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "getAgentFiles",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
    (
        "uploadAgentFile",
        "not here yet: the method waits for an application written in Rust that needs it; the TypeScript SDK has it",
    ),
];

/// How long a request may take, unless the client was given its own
/// [`reqwest::Client`].
pub const TIMEOUT: Duration = Duration::from_secs(30);

/// A client for one server and one key: an application's API key,
/// `af_...`, or a person's session, `fs_...`. Cloning is cheap: clones
/// share their connections.
#[derive(Clone, Debug)]
pub struct Client {
    base: String,
    key: String,
    http: reqwest::Client,
    /// Sent with the next requests as `Idempotency-Key`.
    idempotency_key: Option<String>,
}

/// What can go wrong: the server refused or failed the request, or it
/// could not be reached or understood.
#[derive(Debug)]
pub enum Error {
    /// The server's answer. `code` is one of `invalid`, `unauthenticated`,
    /// `forbidden`, `not_found`, `conflict`, `limit`, `internal` or `broker`.
    Api {
        status: u16,
        code: String,
        message: String,
        /// The answer's `X-Request-Id`, to find it in the server's log.
        request_id: Option<String>,
    },
    /// No answer, or one that was not what the API promises.
    Transport(String),
}

impl Error {
    /// The server's error code, if it answered with one.
    pub fn code(&self) -> Option<&str> {
        match self {
            Error::Api { code, .. } => Some(code),
            Error::Transport(_) => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Api {
                status,
                code,
                message,
                ..
            } => write!(f, "fella-server: {code} ({status}): {message}"),
            Error::Transport(e) => write!(f, "fella-server: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Error {
        Error::Transport(e.without_url().to_string())
    }
}

/// A run to ask for.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct NewRun {
    pub agent_id: String,
    pub task: String,
    /// Up to 10, such as `story:42` or `origin:chat`, for budgets and lists.
    pub labels: Vec<String>,
    /// A compute tier in place of the agent's own model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<i64>,
    /// The most this run may spend.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_usd: Option<f64>,
    /// Files given with the task (RFC 0022): uploads made for this agent
    /// with [`Client::upload`], each given to one run only.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<RunInput>,
    /// The piece of the agent's work it belongs to, such as `chat:42`: runs
    /// on one lane run one at a time. None: a lane of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lane: Option<String>,
    /// How urgent its lane is when places are short: higher first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<i16>,
    /// How long this run may go, in minutes, 1 to 240, in place of its
    /// agent's time limit (RFC 0039).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_minutes: Option<i64>,
    /// The run that starts this one (RFC 0041).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_run_id: Option<String>,
    /// The tools it may call, of its agent's, in place of all of them
    /// (RFC 0043).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    /// The skills it is given, of its agent's (RFC 0043).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skills: Option<Vec<String>>,
    /// Its own model and the profile that serves it (RFC 0048).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
}

/// A file given with a run's task.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct RunInput {
    pub upload: String,
}

impl NewRun {
    pub fn new(agent_id: &str, task: &str) -> NewRun {
        NewRun {
            agent_id: agent_id.to_string(),
            task: task.to_string(),
            labels: Vec::new(),
            tier: None,
            budget_usd: None,
            inputs: Vec::new(),
            lane: None,
            priority: None,
            run_minutes: None,
            parent_run_id: None,
            tools: None,
            skills: None,
            model: None,
            profile_id: None,
        }
    }

    /// Runs it on its own model, served by the profile `profile_id`, in
    /// place of its agent's (RFC 0048).
    pub fn model(mut self, profile_id: &str, model: &str) -> NewRun {
        self.profile_id = Some(profile_id.to_string());
        self.model = Some(model.to_string());
        self
    }

    /// Gives it only these of its agent's tools (RFC 0043).
    pub fn tools(mut self, tools: &[String]) -> NewRun {
        self.tools = Some(tools.to_vec());
        self
    }

    /// Gives it only these of its agent's skills (RFC 0043).
    pub fn skills(mut self, skills: &[String]) -> NewRun {
        self.skills = Some(skills.to_vec());
        self
    }

    /// Makes it a child of `run_id` (RFC 0041): stopped with it, and
    /// waking its agent when it ends.
    pub fn parent(mut self, run_id: &str) -> NewRun {
        self.parent_run_id = Some(run_id.to_string());
        self
    }

    /// Gives it a time limit of its own, in minutes, in place of its
    /// agent's.
    pub fn run_minutes(mut self, minutes: i64) -> NewRun {
        self.run_minutes = Some(minutes);
        self
    }

    /// Puts it on a lane, such as `chat:42`.
    pub fn lane(mut self, lane: &str) -> NewRun {
        self.lane = Some(lane.to_string());
        self
    }

    /// How urgent its lane is: higher starts first.
    pub fn priority(mut self, priority: i16) -> NewRun {
        self.priority = Some(priority);
        self
    }

    /// Given the upload `id` with its task, in `/inputs`.
    pub fn input(mut self, id: &str) -> NewRun {
        self.inputs.push(RunInput {
            upload: id.to_string(),
        });
        self
    }

    pub fn label(mut self, label: &str) -> NewRun {
        self.labels.push(label.to_string());
        self
    }

    /// On compute tier `tier`, within the agent's grade.
    pub fn tier(mut self, tier: i64) -> NewRun {
        self.tier = Some(tier);
        self
    }

    /// Spending at most `usd`.
    pub fn budget(mut self, usd: f64) -> NewRun {
        self.budget_usd = Some(usd);
        self
    }
}

/// A wake to send: an agent to run because something happened.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct NewWake {
    pub agent_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub task: String,
    pub labels: Vec<String>,
    /// What it answers; the same key again wakes nothing more.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// In place of a task: the shift hook is asked at shift time what to
    /// run, and given `data`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub prepare: bool,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub data: Value,
    /// A person waits on it: its shift is not held by the hours for woken
    /// work.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub present: bool,
    /// The piece of the agent's work it belongs to, such as `routine:7`.
    /// None: the agent's own lane.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lane: Option<String>,
    /// How urgent its lane is: higher starts first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<i16>,
}

impl NewWake {
    pub fn new(agent_id: &str, task: &str) -> NewWake {
        NewWake {
            agent_id: agent_id.to_string(),
            task: task.to_string(),
            ..NewWake::default()
        }
    }

    /// A wake whose shift asks the application's shift hook what to run,
    /// giving it `data`.
    pub fn prepare(agent_id: &str, data: Value) -> NewWake {
        NewWake {
            agent_id: agent_id.to_string(),
            prepare: true,
            data,
            ..NewWake::default()
        }
    }

    pub fn label(mut self, label: &str) -> NewWake {
        self.labels.push(label.to_string());
        self
    }

    pub fn key(mut self, key: &str) -> NewWake {
        self.key = Some(key.to_string());
        self
    }

    /// A person waits on this wake, as on a room's answer: it runs outside
    /// the hours for woken work, within the switch and the caps.
    pub fn present(mut self) -> NewWake {
        self.present = true;
        self
    }
}

/// Which runs to list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunsQuery {
    pub agent_id: Option<String>,
    pub label: Option<String>,
    /// Only runs in this state: `queued`, `running` or `ended`. Queued
    /// runs say why they wait in [`Run::waiting_for`].
    pub status: Option<String>,
    /// Only the children of this run (RFC 0041).
    pub parent_run_id: Option<String>,
    /// 1 to 200; 50 when not given.
    pub limit: Option<i64>,
}

/// Which memory records to list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MemoryQuery {
    /// Words to search for, best match first; otherwise the newest first.
    pub q: Option<String>,
    pub kind: Option<MemoryKind>,
    /// Only records older than this id: the next page of 50.
    pub before: Option<i64>,
}

impl MemoryQuery {
    fn pairs(&self) -> Vec<(&'static str, String)> {
        let mut query = Vec::new();
        if let Some(q) = &self.q {
            query.push(("q", q.clone()));
        }
        if let Some(k) = &self.kind {
            query.push(("kind", word(k)));
        }
        if let Some(b) = self.before {
            query.push(("before", b.to_string()));
        }
        query
    }
}

/// Which events of the audit chain to read. Every part is optional, and
/// all given must hold.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AuditQuery {
    /// Only events before this one: the next page.
    pub before: Option<i64>,
    /// 1 to 200; 50 when not given.
    pub limit: Option<i64>,
    /// Words separated by spaces, at most 10: each must be in the event's
    /// action, actor, target or data, in any case.
    pub q: Option<String>,
    /// The part of the action before its dot, such as `page`; several
    /// separated by commas, for an event in any of them.
    pub area: Option<String>,
    /// The kind of the actor in the chain, such as `key` or `person`.
    pub actor: Option<String>,
    /// Only events from the last this many days, 1 to 3650.
    pub days: Option<i64>,
    /// Only events at or after this moment, in place of `days`.
    pub from: Option<chrono::DateTime<chrono::Utc>>,
    /// Only events before this moment: with `from`, one day, say.
    pub to: Option<chrono::DateTime<chrono::Utc>>,
    /// `Some(false)` leaves out the routine: an application's own calls of
    /// a connection's actions and the key uses they cause.
    pub routine: Option<bool>,
}

impl AuditQuery {
    fn pairs(&self) -> Vec<(&'static str, String)> {
        let mut query = Vec::new();
        if let Some(b) = self.before {
            query.push(("before", b.to_string()));
        }
        if let Some(l) = self.limit {
            query.push(("limit", l.to_string()));
        }
        for (name, value) in [("q", &self.q), ("area", &self.area), ("actor", &self.actor)] {
            if let Some(v) = value {
                query.push((name, v.clone()));
            }
        }
        if let Some(d) = self.days {
            query.push(("days", d.to_string()));
        }
        for (name, value) in [("from", &self.from), ("to", &self.to)] {
            if let Some(t) = value {
                query.push((name, t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)));
            }
        }
        if let Some(r) = self.routine {
            query.push(("routine", r.to_string()));
        }
        query
    }
}

impl Client {
    /// A client for the server at `base`, such as `http://127.0.0.1:7080`,
    /// sending `key` as `Authorization: Bearer` with every request, each
    /// within [`TIMEOUT`].
    pub fn new(base: &str, key: &str) -> Result<Client, Error> {
        let http = reqwest::Client::builder().timeout(TIMEOUT).build()?;
        Ok(Client::with_http(base, key, http))
    }

    /// The same, over an HTTP client of the caller's own: another timeout,
    /// a proxy, a connection pool shared with the rest of the program.
    pub fn with_http(base: &str, key: &str, http: reqwest::Client) -> Client {
        Client {
            base: base.trim_end_matches('/').to_string(),
            key: key.to_string(),
            http,
            idempotency_key: None,
        }
    }

    /// The same server with another key, such as a person's session:
    ///
    /// ```no_run
    /// # async fn example(fella: agentfellows_client::Client, session: &str) -> Result<(), agentfellows_client::Error> {
    /// let person = fella.with_key(session);
    /// person.put_connector_secret("web", "brave_search_api_key", "BSA...").await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn with_key(&self, key: &str) -> Client {
        Client {
            key: key.to_string(),
            ..self.clone()
        }
    }

    /// The same client, sending `key` as `Idempotency-Key`: a create sent
    /// again with the same key, after a timeout or a lost answer, is done
    /// once and answered as the first time. Use a new key for each thing
    /// to make, and this client for that one request:
    ///
    /// ```no_run
    /// # async fn example(fella: agentfellows_client::Client) -> Result<(), agentfellows_client::Error> {
    /// use agentfellows_client::NewMember;
    /// let ada = fella
    ///     .with_idempotency_key("hire-ada-2026-10-24")
    ///     .add_member(&NewMember::agent("Ada"))
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn with_idempotency_key(&self, key: &str) -> Client {
        Client {
            idempotency_key: Some(key.to_string()),
            ..self.clone()
        }
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        let req = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(&self.key);
        match &self.idempotency_key {
            Some(k) => req.header("Idempotency-Key", k),
            None => req,
        }
    }

    /// Sends `req` and reads its JSON answer as `T`.
    async fn send<T: DeserializeOwned>(&self, req: reqwest::RequestBuilder) -> Result<T, Error> {
        let response = refused(req.send().await?).await?;
        response
            .json()
            .await
            .map_err(|e| Error::Transport(format!("an answer not as described: {e}")))
    }

    /// Sends `req`, whose answer has no body.
    async fn send_empty(&self, req: reqwest::RequestBuilder) -> Result<(), Error> {
        refused(req.send().await?).await.map(|_| ())
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, Error> {
        self.send(self.request(Method::GET, path)).await
    }

    async fn with_body<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T, Error> {
        self.send(self.request(method, path).json(body)).await
    }

    // The server.

    /// Whether the server answers. Needs no key.
    pub async fn health(&self) -> Result<(), Error> {
        self.get::<Value>("/v1/health").await.map(|_| ())
    }

    /// Each part of the server and whether it is well: the database, the
    /// broker, and the workers that run inside the server. `health` stays
    /// the cheap probe.
    pub async fn health_parts(&self) -> Result<Vec<Part>, Error> {
        field(self.get("/v1/health/parts").await?, "parts")
    }

    /// The API's description, `openapi.json`.
    pub async fn openapi(&self) -> Result<Value, Error> {
        self.get("/v1/openapi.json").await
    }

    /// The server's counters, in Prometheus' text format.
    pub async fn metrics(&self) -> Result<String, Error> {
        let response = refused(self.request(Method::GET, "/v1/metrics").send().await?).await?;
        Ok(response.text().await?)
    }

    // The project and its keys.

    pub async fn project(&self) -> Result<Project, Error> {
        self.get("/v1/project").await
    }

    pub async fn keys(&self) -> Result<Vec<Key>, Error> {
        field(self.get("/v1/keys").await?, "keys")
    }

    /// Makes a key with `scopes`, which must all be the caller's own. Its
    /// secret is in the answer only.
    pub async fn create_key(&self, name: &str, scopes: &[&str]) -> Result<NewKey, Error> {
        let body = json!({ "name": name, "scopes": scopes });
        self.with_body(Method::POST, "/v1/keys", &body).await
    }

    /// Makes a key that stops working at `expires_at` (RFC 0061).
    pub async fn create_key_until(
        &self,
        name: &str,
        scopes: &[&str],
        expires_at: chrono::DateTime<chrono::Utc>,
    ) -> Result<NewKey, Error> {
        let body = json!({ "name": name, "scopes": scopes, "expires_at": expires_at });
        self.with_body(Method::POST, "/v1/keys", &body).await
    }

    /// Rotates a key: a new one with the same name and scopes, its secret
    /// in the answer only; the old one works until it is revoked.
    pub async fn rotate_key(&self, id: &str) -> Result<NewKey, Error> {
        self.with_body(Method::POST, &format!("/v1/keys/{id}/rotate"), &json!({}))
            .await
    }

    pub async fn revoke_key(&self, id: &str) -> Result<Key, Error> {
        self.send(self.request(Method::DELETE, &format!("/v1/keys/{id}")))
            .await
    }

    // The audit chain.

    /// A page of the chain, newest first: before the event `before`, when
    /// given, and at most `limit` (1 to 500).
    pub async fn audit(&self, before: Option<i64>, limit: Option<i64>) -> Result<AuditPage, Error> {
        let mut query = Vec::new();
        if let Some(b) = before {
            query.push(("before", b));
        }
        if let Some(l) = limit {
            query.push(("limit", l));
        }
        self.send(self.request(Method::GET, "/v1/audit").query(&query))
            .await
    }

    /// The chain searched: newest first, only the events that match every
    /// part of `query`. The words are read in the action, the actor, the
    /// target and the data, so an event recorded with
    /// [`record_events`](Client::record_events) is found by the name of
    /// the actor it says acted.
    pub async fn search_audit(&self, query: &AuditQuery) -> Result<AuditPage, Error> {
        self.send(self.request(Method::GET, "/v1/audit").query(&query.pairs()))
            .await
    }

    /// The areas of the chain's actions (the part before the dot), most
    /// events first.
    pub async fn audit_areas(&self) -> Result<Vec<AuditArea>, Error> {
        field(self.get("/v1/audit/areas").await?, "areas")
    }

    /// The same, counting only the last `days` days.
    pub async fn audit_areas_since(&self, days: i64) -> Result<Vec<AuditArea>, Error> {
        let page = self
            .send(
                self.request(Method::GET, "/v1/audit/areas")
                    .query(&[("days", days.to_string())]),
            )
            .await?;
        field(page, "areas")
    }

    /// The same, counting only events from `from` until before `to`.
    pub async fn audit_areas_between(
        &self,
        from: chrono::DateTime<chrono::Utc>,
        to: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<AuditArea>, Error> {
        let secs = chrono::SecondsFormat::Secs;
        let page = self
            .send(self.request(Method::GET, "/v1/audit/areas").query(&[
                ("from", from.to_rfc3339_opts(secs, true)),
                ("to", to.to_rfc3339_opts(secs, true)),
            ]))
            .await?;
        field(page, "areas")
    }

    /// Records the application's own events in the chain, in order and in
    /// one transaction (1 to 100). Needs the scope `audit:write`. The
    /// chain's actor for each is this key; the actor the application names
    /// is in the event's data as `by`. Sent again with the same
    /// [idempotency key](Client::with_idempotency_key), it appends nothing
    /// and answers the same:
    ///
    /// ```no_run
    /// # async fn example(fella: agentfellows_client::Client) -> Result<(), agentfellows_client::Error> {
    /// use agentfellows_client::NewAuditEvent;
    /// let event = NewAuditEvent::new("person", "ada", "page.edited", "page", "home")
    ///     .data(serde_json::json!({ "title": "Home" }));
    /// let recorded = fella
    ///     .with_idempotency_key("edit-8812")
    ///     .record_events(&[event])
    ///     .await?;
    /// println!("seq {}", recorded[0].seq);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn record_events(&self, events: &[NewAuditEvent]) -> Result<Vec<Event>, Error> {
        let body = json!({ "events": events });
        let answer: Value = self
            .with_body(Method::POST, "/v1/audit/events", &body)
            .await?;
        field(answer, "events")
    }

    /// Recomputes the chain.
    pub async fn verify_audit(&self) -> Result<Verification, Error> {
        self.get("/v1/audit/verify").await
    }

    // People and their passkeys. The ceremonies' options and the browser's
    // answers pass through as JSON.

    pub async fn people(&self) -> Result<Vec<Person>, Error> {
        field(self.get("/v1/people").await?, "people")
    }

    /// Invites a person: the invite, shown once, lets them register a
    /// passkey. Invited by a key, the project's first person, they are an
    /// admin; [`Client::invite_person_as`] names the role.
    pub async fn invite_person(&self, name: &str) -> Result<Invited, Error> {
        self.with_body(Method::POST, "/v1/people", &json!({ "name": name }))
            .await
    }

    /// Invites a person with a role: `admin`, `operator` or `viewer`
    /// (RFC 0061).
    pub async fn invite_person_as(&self, name: &str, role: &str) -> Result<Invited, Error> {
        let body = json!({ "name": name, "role": role });
        self.with_body(Method::POST, "/v1/people", &body).await
    }

    /// A new sign-in link for someone already in the project, who stays the
    /// same person; with `remove_old`, their passkeys, recovery codes and
    /// sessions stop working. An admin's passkey session only.
    pub async fn make_sign_in_link(&self, id: &str, remove_old: bool) -> Result<Invited, Error> {
        let body = json!({ "remove_old": remove_old });
        self.with_body(
            Method::POST,
            &format!("/v1/people/{id}/sign-in-link"),
            &body,
        )
        .await
    }

    /// Gives a person another role; an admin's passkey session only.
    pub async fn set_person_role(&self, id: &str, role: &str) -> Result<Person, Error> {
        let body = json!({ "role": role });
        self.with_body(Method::PUT, &format!("/v1/people/{id}/role"), &body)
            .await
    }

    /// The signed-in person, their role and its scopes; a person's
    /// session only.
    pub async fn me(&self) -> Result<Me, Error> {
        self.get("/v1/me").await
    }

    /// Removes a person who has left: they can no longer sign in. Only
    /// another person, with a passkey's session, may.
    pub async fn remove_person(&self, id: &str) -> Result<Person, Error> {
        self.send(self.request(Method::DELETE, &format!("/v1/people/{id}")))
            .await
    }

    pub async fn start_registration(&self, invite: &str) -> Result<Ceremony, Error> {
        let body = json!({ "invite": invite });
        self.with_body(Method::POST, "/v1/passkeys/register/start", &body)
            .await
    }

    /// Finishes registering with the browser's answer, which signs the
    /// person in.
    pub async fn finish_registration(
        &self,
        ceremony: &str,
        credential: &Value,
        name: Option<&str>,
    ) -> Result<SignedIn, Error> {
        let mut body = json!({ "ceremony": ceremony, "credential": credential });
        if let Some(n) = name {
            body["name"] = json!(n);
        }
        self.with_body(Method::POST, "/v1/passkeys/register/finish", &body)
            .await
    }

    pub async fn start_sign_in(&self, person_id: &str) -> Result<Ceremony, Error> {
        let body = json!({ "person_id": person_id });
        self.with_body(Method::POST, "/v1/passkeys/sign-in/start", &body)
            .await
    }

    pub async fn finish_sign_in(
        &self,
        ceremony: &str,
        credential: &Value,
    ) -> Result<SignedIn, Error> {
        let body = json!({ "ceremony": ceremony, "credential": credential });
        self.with_body(Method::POST, "/v1/passkeys/sign-in/finish", &body)
            .await
    }

    /// The signed-in person's passkeys, oldest first.
    pub async fn passkeys(&self) -> Result<Vec<PasskeyInfo>, Error> {
        field(self.get("/v1/passkeys").await?, "passkeys")
    }

    /// How many recovery codes the signed-in person has left.
    pub async fn recovery_codes_left(&self) -> Result<i64, Error> {
        field(self.get("/v1/passkeys").await?, "recovery_codes_left")
    }

    /// Removes one of the signed-in person's passkeys; never their last.
    pub async fn remove_passkey(&self, id: &str) -> Result<(), Error> {
        self.send_empty(self.request(Method::DELETE, &format!("/v1/passkeys/{id}")))
            .await
    }

    /// Starts adding another passkey for the signed-in person this client
    /// acts for (`with_key(session)`).
    pub async fn start_adding_passkey(&self) -> Result<Ceremony, Error> {
        self.with_body(Method::POST, "/v1/passkeys/add/start", &json!({}))
            .await
    }

    /// Keeps the passkey added, from the browser's answer. Answers its id.
    pub async fn finish_adding_passkey(
        &self,
        ceremony: &str,
        credential: &Value,
        name: Option<&str>,
    ) -> Result<String, Error> {
        let mut body = json!({ "ceremony": ceremony, "credential": credential });
        if let Some(n) = name {
            body["name"] = json!(n);
        }
        let answer: Value = self
            .with_body(Method::POST, "/v1/passkeys/add/finish", &body)
            .await?;
        field(answer, "passkey_id")
    }

    /// Ten new recovery codes for the signed-in person, shown only now;
    /// the unused ones they had stop working.
    pub async fn new_recovery_codes(&self) -> Result<Vec<String>, Error> {
        let answer: Value = self
            .with_body(Method::POST, "/v1/recovery-codes", &json!({}))
            .await?;
        field(answer, "recovery_codes")
    }

    /// Signs in with a recovery code, which is then used up.
    pub async fn recover_with_code(&self, code: &str) -> Result<Recovered, Error> {
        let body = json!({ "code": code });
        self.with_body(Method::POST, "/v1/recovery-codes/sign-in", &body)
            .await
    }

    /// Ends the session this client sends.
    pub async fn sign_out(&self) -> Result<(), Error> {
        self.send_empty(self.request(Method::POST, "/v1/sign-out"))
            .await
    }

    /// Issues a session to one of the signed-in person's devices, named
    /// `name` (RFC 0010). This client must send a passkey's session; the
    /// answer holds the device's token, shown once.
    pub async fn issue_session(&self, name: &str) -> Result<IssuedSession, Error> {
        self.with_body(Method::POST, "/v1/sessions", &json!({ "name": name }))
            .await
    }

    /// The signed-in person's open sessions, newest first.
    pub async fn sessions(&self) -> Result<Vec<SessionInfo>, Error> {
        field(self.get("/v1/sessions").await?, "sessions")
    }

    /// Ends one of the signed-in person's own sessions.
    pub async fn end_session(&self, id: &str) -> Result<(), Error> {
        self.send_empty(self.request(Method::DELETE, &format!("/v1/sessions/{id}")))
            .await
    }

    // The organisation.

    pub async fn grades(&self) -> Result<Vec<Grade>, Error> {
        field(self.get("/v1/grades").await?, "grades")
    }

    pub async fn create_grade(&self, grade: &GradeInput) -> Result<Grade, Error> {
        self.with_body(Method::POST, "/v1/grades", grade).await
    }

    pub async fn replace_grade(&self, id: &str, grade: &GradeInput) -> Result<Grade, Error> {
        self.with_body(Method::PUT, &format!("/v1/grades/{id}"), grade)
            .await
    }

    pub async fn roles(&self) -> Result<Vec<Role>, Error> {
        field(self.get("/v1/roles").await?, "roles")
    }

    pub async fn create_role(&self, role: &RoleInput) -> Result<Role, Error> {
        self.with_body(Method::POST, "/v1/roles", role).await
    }

    pub async fn replace_role(&self, id: &str, role: &RoleInput) -> Result<Role, Error> {
        self.with_body(Method::PUT, &format!("/v1/roles/{id}"), role)
            .await
    }

    pub async fn groups(&self) -> Result<Vec<Group>, Error> {
        field(self.get("/v1/groups").await?, "groups")
    }

    pub async fn create_group(&self, group: &GroupInput) -> Result<Group, Error> {
        self.with_body(Method::POST, "/v1/groups", group).await
    }

    /// Creates a group with the id the application chose, a UUID, so a
    /// copy it keeps of the organisation can use the same one.
    pub async fn create_group_with_id(&self, id: &str, group: &GroupInput) -> Result<Group, Error> {
        let mut body =
            serde_json::to_value(group).map_err(|e| Error::Transport(format!("a group: {e}")))?;
        body["id"] = json!(id);
        self.with_body(Method::POST, "/v1/groups", &body).await
    }

    pub async fn replace_group(&self, id: &str, group: &GroupInput) -> Result<Group, Error> {
        self.with_body(Method::PUT, &format!("/v1/groups/{id}"), group)
            .await
    }

    pub async fn members(&self) -> Result<Vec<Member>, Error> {
        field(self.get("/v1/members").await?, "members")
    }

    pub async fn add_member(&self, member: &NewMember) -> Result<Member, Error> {
        self.with_body(Method::POST, "/v1/members", member).await
    }

    /// A new name, group, role, grade or manager.
    pub async fn move_member(&self, id: &str, place: &Place) -> Result<Member, Error> {
        self.with_body(Method::PUT, &format!("/v1/members/{id}"), place)
            .await
    }

    /// Pauses, resumes, retires or reinstates a member. Retiring ends the
    /// member's lead of any group and stops its runs; setting a retired
    /// member active reinstates it (RFC 0049).
    ///
    /// ```no_run
    /// # async fn example(fella: agentfellows_client::Client, ada: &str) -> Result<(), agentfellows_client::Error> {
    /// use agentfellows_client::MemberStatus;
    /// fella.set_member_status(ada, MemberStatus::Paused, "her posts need a review").await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn set_member_status(
        &self,
        id: &str,
        status: MemberStatus,
        reason: &str,
    ) -> Result<Member, Error> {
        let body = json!({ "status": status, "reason": reason });
        self.with_body(Method::PUT, &format!("/v1/members/{id}/status"), &body)
            .await
    }

    /// Deletes a retired agent and its history for good (RFC 0076). Nothing
    /// brings it back, so the server takes it only from an admin's fresh
    /// session ([`Client::with_key`]), never from an API key, and only with
    /// the agent's name given again.
    pub async fn delete_member(&self, id: &str, name: &str) -> Result<(), Error> {
        self.send_empty(
            self.request(Method::DELETE, &format!("/v1/members/{id}"))
                .query(&[("name", name)]),
        )
        .await
    }

    // Agents and what they are checked against.

    pub async fn tools(&self) -> Result<Vec<Tool>, Error> {
        field(self.get("/v1/tools").await?, "tools")
    }

    pub async fn add_tool(&self, tool: &Tool) -> Result<Tool, Error> {
        self.with_body(Method::POST, "/v1/tools", tool).await
    }

    /// Replaces a tool of the catalog: its description, schema, address
    /// and approval; its name and kind stay.
    pub async fn replace_tool(&self, tool: &Tool) -> Result<Tool, Error> {
        self.with_body(Method::PUT, &format!("/v1/tools/{}", tool.name), tool)
            .await
    }

    /// Takes a tool out of the catalog: no agent can call it until it is
    /// added again.
    pub async fn remove_tool(&self, name: &str) -> Result<(), Error> {
        self.send_empty(self.request(Method::DELETE, &format!("/v1/tools/{name}")))
            .await
    }

    pub async fn profiles(&self) -> Result<Vec<Profile>, Error> {
        field(self.get("/v1/profiles").await?, "profiles")
    }

    pub async fn create_profile(&self, profile: &Profile) -> Result<Profile, Error> {
        self.with_body(Method::POST, "/v1/profiles", profile).await
    }

    /// Changes a profile in place, as when a project's providers move to
    /// one agent-workspace service; agents and tiers keep pointing at it.
    pub async fn change_profile(&self, id: &str, profile: &Profile) -> Result<Profile, Error> {
        self.with_body(Method::PUT, &format!("/v1/profiles/{id}"), profile)
            .await
    }

    pub async fn tiers(&self) -> Result<Vec<Tier>, Error> {
        field(self.get("/v1/tiers").await?, "tiers")
    }

    /// Sets tier `tier` (0 to 5), or clears it with `None`. Answers what it
    /// now is.
    pub async fn set_tier(&self, tier: i64, to: Option<&Tier>) -> Result<Option<Tier>, Error> {
        let answer: Value = self
            .with_body(Method::PUT, &format!("/v1/tiers/{tier}"), &to)
            .await?;
        field(answer, "to")
    }

    pub async fn agent(&self, id: &str) -> Result<Agent, Error> {
        self.get(&format!("/v1/agents/{id}")).await
    }

    /// Keeps `settings` as the agent's next revision, once the server has
    /// checked them against the catalog, the project and its grade.
    pub async fn revise_agent(&self, id: &str, settings: &Settings) -> Result<Agent, Error> {
        self.with_body(Method::PUT, &format!("/v1/agents/{id}/settings"), settings)
            .await
    }

    pub async fn revisions(&self, id: &str) -> Result<Vec<Revision>, Error> {
        field(
            self.get(&format!("/v1/agents/{id}/revisions")).await?,
            "revisions",
        )
    }

    pub async fn restore_agent(&self, id: &str, revision: i64) -> Result<Agent, Error> {
        let body = json!({ "revision": revision });
        self.with_body(Method::POST, &format!("/v1/agents/{id}/restore"), &body)
            .await
    }

    // The project's skill library (RFC 0052).

    /// The skills the library holds now, by name.
    pub async fn skills(&self) -> Result<Vec<LibrarySkill>, Error> {
        field(self.get("/v1/skills").await?, "skills")
    }

    /// A skill in the library: its current version, or `version`.
    pub async fn skill(&self, name: &str, version: Option<i32>) -> Result<SkillVersion, Error> {
        let mut req = self.request(Method::GET, &format!("/v1/skills/{name}"));
        if let Some(v) = version {
            req = req.query(&[("version", v)]);
        }
        self.send(req).await
    }

    /// One file of a library skill as text, of `version` or the current
    /// one (RFC 0054).
    pub async fn skill_file(
        &self,
        name: &str,
        path: &str,
        version: Option<i32>,
    ) -> Result<SkillFileText, Error> {
        let mut req = self
            .request(Method::GET, &format!("/v1/skills/{name}/file"))
            .query(&[("path", path)]);
        if let Some(v) = version {
            req = req.query(&[("version", v)]);
        }
        self.send(req).await
    }

    /// Saves a skill's files as a new version, or answers the current one
    /// with `unchanged` when the files and source are the same.
    pub async fn save_skill(&self, name: &str, skill: &NewSkill) -> Result<SkillVersion, Error> {
        self.with_body(Method::PUT, &format!("/v1/skills/{name}"), skill)
            .await
    }

    /// Removes a skill from the library; refused while an agent names it.
    pub async fn remove_skill(&self, name: &str) -> Result<(), Error> {
        self.send_empty(self.request(Method::DELETE, &format!("/v1/skills/{name}")))
            .await
    }

    // A project's own connectors (RFC 0070).

    /// The project's own connectors, by name, with their newest and
    /// approved versions.
    pub async fn project_connectors(&self) -> Result<Vec<ProjectConnectorListed>, Error> {
        field(self.get("/v1/project-connectors").await?, "connectors")
    }

    /// A version of the project's connector `name`: `version`, or its newest.
    pub async fn project_connector(
        &self,
        name: &str,
        version: Option<i32>,
    ) -> Result<ProjectConnector, Error> {
        let mut req = self.request(Method::GET, &format!("/v1/project-connectors/{name}"));
        if let Some(v) = version {
            req = req.query(&[("version", v)]);
        }
        self.send(req).await
    }

    /// Adds a connector of the project's own as its version 1, to wait for
    /// an admin's approval. Its name is the connector file's.
    pub async fn add_project_connector(
        &self,
        connector: &NewProjectConnector,
    ) -> Result<ProjectConnector, Error> {
        self.with_body(Method::POST, "/v1/project-connectors", connector)
            .await
    }

    /// Drafts a connector from an OpenAPI 3 description, as `fella
    /// connectors draft` does, and checks it; nothing is kept.
    pub async fn draft_project_connector(
        &self,
        from: &ProjectConnectorDraftFrom,
    ) -> Result<ProjectConnectorDrafted, Error> {
        self.with_body(Method::POST, "/v1/project-connectors/draft", from)
            .await
    }

    /// Saves a new version of the project's connector `name`; the version
    /// approved before stays in use until this one is approved.
    pub async fn save_project_connector(
        &self,
        name: &str,
        connector: &NewProjectConnector,
    ) -> Result<ProjectConnector, Error> {
        self.with_body(
            Method::PUT,
            &format!("/v1/project-connectors/{name}"),
            connector,
        )
        .await
    }

    /// Approves `version` of `name`, whose files have `digest`: an admin's
    /// passkey session alone, from a recent sign-in.
    pub async fn approve_project_connector(
        &self,
        name: &str,
        version: i32,
        digest: &str,
    ) -> Result<ProjectConnector, Error> {
        let body = json!({ "version": version, "digest": digest });
        self.with_body(
            Method::POST,
            &format!("/v1/project-connectors/{name}/approve"),
            &body,
        )
        .await
    }

    /// Removes every version of the project's connector `name`: an
    /// admin's passkey session alone.
    pub async fn remove_project_connector(&self, name: &str) -> Result<(), Error> {
        self.send_empty(self.request(Method::DELETE, &format!("/v1/project-connectors/{name}")))
            .await
    }

    // A project's plugins (RFC 0053).

    /// The installed plugins, by name.
    pub async fn plugins(&self) -> Result<Vec<Plugin>, Error> {
        field(self.get("/v1/plugins").await?, "plugins")
    }

    /// An installed plugin.
    pub async fn plugin(&self, name: &str) -> Result<Plugin, Error> {
        self.get(&format!("/v1/plugins/{name}")).await
    }

    /// Scans an installed plugin's files again (RFC 0056).
    pub async fn plugin_scan(&self, name: &str) -> Result<PluginScan, Error> {
        self.get(&format!("/v1/plugins/{name}/scan")).await
    }

    /// Plans a change to a plugin, writing nothing; show it, then apply it
    /// by its fingerprint. An update to the release installed makes no
    /// plan and answers the plugin as it is.
    pub async fn plan_plugin(&self, plan: &NewPluginPlan) -> Result<PluginPlanned, Error> {
        let answer: Value = self
            .with_body(Method::POST, "/v1/plugins/plans", plan)
            .await?;
        let unread =
            |e: serde_json::Error| Error::Transport(format!("an answer not as described: {e}"));
        if answer["unchanged"] == true {
            let plugin = serde_json::from_value(answer["plugin"].clone()).map_err(unread)?;
            Ok(PluginPlanned::Unchanged(plugin))
        } else {
            Ok(PluginPlanned::Plan(
                serde_json::from_value(answer).map_err(unread)?,
            ))
        }
    }

    /// Applies a plan when it is still the change shown, or answers the
    /// plan its source makes now, to show and ask again. A plan applied,
    /// replaced or expired is refused with 410, code `gone`.
    pub async fn apply_plugin(&self, id: &str, fingerprint: &str) -> Result<PluginApplied, Error> {
        let response = self
            .request(Method::POST, &format!("/v1/plugins/plans/{id}/apply"))
            .json(&serde_json::json!({ "fingerprint": fingerprint }))
            .send()
            .await?;
        if response.status() == reqwest::StatusCode::CONFLICT {
            let status = response.status();
            let request_id = request_id_of(&response);
            let body: Value = response.json().await.unwrap_or(Value::Null);
            if body["error"]["code"] == "changed" {
                let plan = serde_json::from_value(body["plan"].clone())
                    .map_err(|e| Error::Transport(format!("an answer not as described: {e}")))?;
                return Ok(PluginApplied::Changed(plan));
            }
            return Err(api_error(status, request_id, &body));
        }
        let answer: Value = refused(response)
            .await?
            .json()
            .await
            .map_err(|e| Error::Transport(format!("an answer not as described: {e}")))?;
        if answer.get("removed").is_some() {
            return Ok(PluginApplied::Done(None));
        }
        let plugin = serde_json::from_value(answer)
            .map_err(|e| Error::Transport(format!("an answer not as described: {e}")))?;
        Ok(PluginApplied::Done(Some(plugin)))
    }

    // Runs, holds and budgets.

    pub async fn runs(&self, q: &RunsQuery) -> Result<Vec<Run>, Error> {
        let mut query: Vec<(&str, String)> = Vec::new();
        if let Some(a) = &q.agent_id {
            query.push(("agent_id", a.clone()));
        }
        if let Some(l) = &q.label {
            query.push(("label", l.clone()));
        }
        if let Some(s) = &q.status {
            query.push(("status", s.clone()));
        }
        if let Some(p) = &q.parent_run_id {
            query.push(("parent_run_id", p.clone()));
        }
        if let Some(n) = q.limit {
            query.push(("limit", n.to_string()));
        }
        let answer: Value = self
            .send(self.request(Method::GET, "/v1/runs").query(&query))
            .await?;
        field(answer, "runs")
    }

    /// Asks for a run: queued for its session, or ended as refused with the
    /// first hold's sentence, which is the run's `reason`. A run asked for
    /// again after a lost answer should go through
    /// [`with_idempotency_key`](Client::with_idempotency_key).
    pub async fn request_run(&self, run: &NewRun) -> Result<Run, Error> {
        self.with_body(Method::POST, "/v1/runs", run).await
    }

    pub async fn run(&self, id: &str) -> Result<Run, Error> {
        self.get(&format!("/v1/runs/{id}")).await
    }

    /// A run's session events after `after`: what a page following the run
    /// reads, a page at a time.
    pub async fn run_events(&self, id: &str, after: i64) -> Result<RunEvents, Error> {
        self.get(&format!("/v1/runs/{id}/events?after={after}"))
            .await
    }

    /// The shell commands a run's agent ran or tried under `builtins:
    /// guarded`, oldest first, each with what decided it (RFC 0066). Each
    /// is JSON as `RunCommand` in the description.
    pub async fn run_commands(&self, id: &str) -> Result<Vec<Value>, Error> {
        field(
            self.get(&format!("/v1/runs/{id}/commands")).await?,
            "commands",
        )
    }

    /// What a run's harness printed: the agent's own account.
    pub async fn run_output(&self, id: &str) -> Result<String, Error> {
        let response = refused(
            self.request(Method::GET, &format!("/v1/runs/{id}/output"))
                .send()
                .await?,
        )
        .await?;
        response
            .text()
            .await
            .map_err(|e| Error::Transport(format!("an answer not as described: {e}")))
    }

    /// Imports a run that ended elsewhere, kept under its own id; sent
    /// again, it answers the run as kept and changes nothing.
    pub async fn import_run(&self, run: &PastRun) -> Result<Run, Error> {
        self.with_body(Method::POST, "/v1/imports/runs", run).await
    }

    /// Stops one run, leaving its agent as it is.
    pub async fn stop_run(&self, id: &str) -> Result<Run, Error> {
        self.send(self.request(Method::POST, &format!("/v1/runs/{id}/stop")))
            .await
    }

    /// A project's schedules, by key.
    pub async fn schedules(&self) -> Result<Vec<Schedule>, Error> {
        field(self.get("/v1/schedules").await?, "schedules")
    }

    pub async fn schedule(&self, key: &str) -> Result<Schedule, Error> {
        self.get(&format!("/v1/schedules/{key}")).await
    }

    /// Sets the schedule under `key`, replacing the one there.
    pub async fn put_schedule(&self, key: &str, s: &NewSchedule) -> Result<Schedule, Error> {
        self.with_body(Method::PUT, &format!("/v1/schedules/{key}"), s)
            .await
    }

    pub async fn remove_schedule(&self, key: &str) -> Result<(), Error> {
        let path = format!("/v1/schedules/{key}");
        self.send_empty(self.request(Method::DELETE, &path)).await
    }

    /// A project's timers that have not come yet, soonest first.
    pub async fn timers(&self) -> Result<Vec<Timer>, Error> {
        field(self.get("/v1/timers").await?, "timers")
    }

    pub async fn timer(&self, key: &str) -> Result<Timer, Error> {
        self.get(&format!("/v1/timers/{key}")).await
    }

    /// Sets the timer under `key`: setting it again moves it.
    pub async fn put_timer(&self, key: &str, t: &NewTimer) -> Result<Timer, Error> {
        self.with_body(Method::PUT, &format!("/v1/timers/{key}"), t)
            .await
    }

    pub async fn remove_timer(&self, key: &str) -> Result<(), Error> {
        let path = format!("/v1/timers/{key}");
        self.send_empty(self.request(Method::DELETE, &path)).await
    }

    /// A project's waits, by key, with how each stands.
    pub async fn waits(&self) -> Result<Vec<Wait>, Error> {
        field(self.get("/v1/waits").await?, "waits")
    }

    pub async fn wait(&self, key: &str) -> Result<Wait, Error> {
        self.get(&format!("/v1/waits/{key}")).await
    }

    /// Waits for the signal `key`: when it comes, the agent is woken with
    /// the wait's task and the signal's data.
    ///
    /// ```no_run
    /// # async fn example(af: agentfellows_client::Client, writer: &str) -> Result<(), agentfellows_client::Error> {
    /// use std::time::Duration;
    /// use agentfellows_client::NewWait;
    /// let wait = NewWait::new(writer, "Publish the announcement for v2.4.")
    ///     .timeout(Duration::from_secs(24 * 60 * 60), "Tell the team the v2.4 deploy is late.");
    /// af.put_wait("deploy:v2.4:done", &wait).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn put_wait(&self, key: &str, w: &NewWait) -> Result<Wait, Error> {
        self.with_body(Method::PUT, &format!("/v1/waits/{key}"), w)
            .await
    }

    pub async fn remove_wait(&self, key: &str) -> Result<(), Error> {
        let path = format!("/v1/waits/{key}");
        self.send_empty(self.request(Method::DELETE, &path)).await
    }

    /// Sends the signal `key` with `data`. Answers whether a wait took it;
    /// one that none has is kept for the next wait on its key. Needs the
    /// scope `signals:send`.
    pub async fn send_signal(&self, key: &str, data: Value) -> Result<bool, Error> {
        let body = json!({ "data": data });
        let answer: Value = self
            .with_body(Method::POST, &format!("/v1/signals/{key}"), &body)
            .await?;
        field(answer, "delivered")
    }

    /// The project's limits: how many of its runs at once under each of
    /// its keys, with how many are going now. Needs `wakes:read`.
    pub async fn limits(&self) -> Result<Vec<Limit>, Error> {
        field(self.get("/v1/limits").await?, "limits")
    }

    /// Holds the project's runs under `key` to `max_concurrent` at once,
    /// such as [`profile_key`] of a model on this machine to 1. Needs
    /// `wakes:write`.
    pub async fn set_limit(&self, key: &str, max_concurrent: i32) -> Result<Limit, Error> {
        let body = json!({ "max_concurrent": max_concurrent });
        self.with_body(Method::PUT, &format!("/v1/limits/{key}"), &body)
            .await
    }

    /// Removes one of the project's limits. Needs `wakes:write`.
    pub async fn remove_limit(&self, key: &str) -> Result<(), Error> {
        let path = format!("/v1/limits/{key}");
        self.send_empty(self.request(Method::DELETE, &path)).await
    }

    /// Where the application is asked what a shift that prepares runs.
    pub async fn shift_hook(&self) -> Result<String, Error> {
        field(self.get("/v1/shift-hook").await?, "url")
    }

    /// Sets where the application is asked what a shift that prepares runs.
    pub async fn set_shift_hook(&self, url: &str) -> Result<(), Error> {
        let _: Value = self
            .with_body(Method::PUT, "/v1/shift-hook", &json!({ "url": url }))
            .await?;
        Ok(())
    }

    pub async fn remove_shift_hook(&self) -> Result<(), Error> {
        self.send_empty(self.request(Method::DELETE, "/v1/shift-hook"))
            .await
    }

    /// When woken work may start, and what it may spend.
    pub async fn wake_settings(&self) -> Result<WakeSettings, Error> {
        self.get("/v1/wake-settings").await
    }

    pub async fn set_wake_settings(&self, s: &WakeSettings) -> Result<WakeSettings, Error> {
        self.with_body(Method::PUT, "/v1/wake-settings", s).await
    }

    /// The project's warm sandboxes, newest first (RFC 0069).
    pub async fn warm_sandboxes(&self) -> Result<Vec<WarmSandbox>, Error> {
        let list: WarmSandboxList = self.get("/v1/warm-sandboxes").await?;
        Ok(list.warm_sandboxes)
    }

    /// Ends a warm sandbox; one a run is going in is refused.
    pub async fn end_warm_sandbox(&self, id: &str) -> Result<(), Error> {
        self.send_empty(self.request(Method::DELETE, &format!("/v1/warm-sandboxes/{id}")))
            .await
    }

    pub async fn warm_settings(&self) -> Result<WarmSettings, Error> {
        self.get("/v1/warm-sandboxes/settings").await
    }

    /// Sets how many sandboxes the project keeps warm; a lower limit ends
    /// the oldest over it.
    pub async fn set_warm_settings(&self, s: &WarmSettings) -> Result<WarmSettings, Error> {
        self.with_body(Method::PUT, "/v1/warm-sandboxes/settings", s)
            .await
    }

    /// Wakes an agent because something happened. Its wakes that arrive
    /// together become one run, through its pre-flight; one with a key
    /// already used wakes nothing more. Answers whether it was new:
    ///
    /// ```no_run
    /// # async fn example(fella: agentfellows_client::Client, ada: &str) -> Result<(), agentfellows_client::Error> {
    /// use agentfellows_client::NewWake;
    /// let wake = NewWake::new(ada, "Your story 42 was sent back: see the review.")
    ///     .label("story:42")
    ///     .key("story:42:returned:3");
    /// fella.wake_agent(&wake).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn wake_agent(&self, wake: &NewWake) -> Result<bool, Error> {
        let answer: Value = self.with_body(Method::POST, "/v1/wakes", wake).await?;
        field(answer, "woken")
    }

    /// The project's latest shifts, newest first: one agent's, or every
    /// agent's. `limit` is 1 to 100, 20 when not given. Needs the scope
    /// `runs:read`.
    pub async fn shifts(
        &self,
        agent_id: Option<&str>,
        limit: Option<i64>,
    ) -> Result<Vec<Shift>, Error> {
        let query = Self::agent_and_limit(agent_id, limit);
        let answer: Value = self
            .send(self.request(Method::GET, "/v1/shifts").query(&query))
            .await?;
        field(answer, "shifts")
    }

    /// The project's latest wakes, newest first, answered or not, each
    /// with the shift that answered it. Needs the scope `runs:read`.
    pub async fn wakes(
        &self,
        agent_id: Option<&str>,
        limit: Option<i64>,
    ) -> Result<Vec<WakeRecord>, Error> {
        let query = Self::agent_and_limit(agent_id, limit);
        let answer: Value = self
            .send(self.request(Method::GET, "/v1/wakes").query(&query))
            .await?;
        field(answer, "wakes")
    }

    fn agent_and_limit(agent_id: Option<&str>, limit: Option<i64>) -> Vec<(&'static str, String)> {
        let mut query = Vec::new();
        if let Some(a) = agent_id {
            query.push(("agent_id", a.to_string()));
        }
        if let Some(l) = limit {
            query.push(("limit", l.to_string()));
        }
        query
    }

    pub async fn holds(&self) -> Result<Vec<Hold>, Error> {
        field(self.get("/v1/holds").await?, "holds")
    }

    /// Sets a hold; `stop_all`, the kill switch, also stops every run.
    pub async fn set_hold(&self, hold: &NewHold) -> Result<Hold, Error> {
        self.with_body(Method::POST, "/v1/holds", hold).await
    }

    pub async fn clear_hold(&self, id: &str) -> Result<(), Error> {
        self.send_empty(self.request(Method::DELETE, &format!("/v1/holds/{id}")))
            .await
    }

    pub async fn budgets(&self) -> Result<Vec<Budget>, Error> {
        field(self.get("/v1/budgets").await?, "budgets")
    }

    /// The project's totals by day and agent over its last `days` days,
    /// from 1 to 90, today included: spend, runs by outcome, run times and
    /// decisions.
    pub async fn insights(&self, days: u32) -> Result<Insights, Error> {
        self.get(&format!("/v1/insights?days={days}")).await
    }

    /// Sets a budget, replacing the one for the same scope and period:
    ///
    /// ```no_run
    /// # async fn example(fella: agentfellows_client::Client) -> Result<(), agentfellows_client::Error> {
    /// use agentfellows_client::{NewBudget, Period, Scope};
    /// let budget = fella
    ///     .set_budget(&NewBudget { scope: Scope::Label("story:42".into()), period: Period::Month, limit_usd: 5.0 })
    ///     .await?;
    /// println!("${} of ${} spent this month", budget.spent_usd, budget.limit_usd);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn set_budget(&self, budget: &NewBudget) -> Result<Budget, Error> {
        self.with_body(Method::PUT, "/v1/budgets", budget).await
    }

    pub async fn remove_budget(&self, id: &str) -> Result<(), Error> {
        self.send_empty(self.request(Method::DELETE, &format!("/v1/budgets/{id}")))
            .await
    }

    // The tool gateway's settings.

    /// The guardrail policy, agent-guard's `{"rules": [...]}`.
    pub async fn policy(&self) -> Result<Value, Error> {
        self.get("/v1/policy").await
    }

    /// The command rules a command meets, in order: the project's own,
    /// then agent-guard's defaults, each marked with `default` (RFC 0066).
    pub async fn command_rules(&self) -> Result<Vec<Value>, Error> {
        field(self.get("/v1/policy/commands").await?, "rules")
    }

    pub async fn set_policy(&self, policy: &Value) -> Result<Value, Error> {
        self.with_body(Method::PUT, "/v1/policy", policy).await
    }

    // A project's settings as one document (RFC 0024).

    /// The project's settings as one document, with no secret in it; a
    /// person's session adds their own as `you`.
    pub async fn settings(&self) -> Result<Value, Error> {
        self.get("/v1/settings").await
    }

    /// What applying `document` would change, changing nothing: a
    /// person's session.
    pub async fn settings_dry_run(&self, document: &Value) -> Result<Value, Error> {
        self.with_body(Method::PUT, "/v1/settings?dry_run=true", document)
            .await
    }

    /// Starts the passkey assertion that applies `sections` of `document`,
    /// with the signed-in person's passkey session.
    pub async fn import_settings_start(
        &self,
        document: &Value,
        sections: &[&str],
    ) -> Result<Ceremony, Error> {
        self.with_body(
            Method::POST,
            "/v1/settings/start",
            &json!({ "document": document, "sections": sections }),
        )
        .await
    }

    /// Applies `sections` of `document` with the person's passkey answer:
    /// the same document and sections the ceremony was started for.
    /// Answers `{"applied": [...], "digest": "sha256:..."}`.
    pub async fn import_settings_finish(
        &self,
        ceremony: &str,
        credential: &Value,
        document: &Value,
        sections: &[&str],
    ) -> Result<Value, Error> {
        let body = json!({
            "ceremony": ceremony, "credential": credential,
            "document": document, "sections": sections,
        });
        self.with_body(Method::POST, "/v1/settings/finish", &body)
            .await
    }

    /// A new webhook secret, `whs_...`, replacing the one before: shown
    /// only now. Check each webhook call with it ([`webhook::verify`]).
    pub async fn new_webhook_secret(&self) -> Result<String, Error> {
        let answer: Value = self
            .send(self.request(Method::POST, "/v1/webhook-secret"))
            .await?;
        field(answer, "secret")
    }

    // The event webhook: the audit chain delivered as it grows.

    /// Where the project's events go; not found when nowhere.
    pub async fn event_endpoint(&self) -> Result<EventEndpoint, Error> {
        self.get("/v1/event-endpoint").await
    }

    /// Sets where the project's events go, replacing the endpoint before;
    /// the project needs a webhook secret first, which signs each batch:
    ///
    /// ```no_run
    /// # async fn example(fella: agentfellows_client::Client) -> Result<(), agentfellows_client::Error> {
    /// use agentfellows_client::NewEventEndpoint;
    /// let endpoint = NewEventEndpoint::new("http://127.0.0.1:7071/fella/events")
    ///     .action("run.")
    ///     .action("approval.");
    /// fella.set_event_endpoint(&endpoint).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn set_event_endpoint(
        &self,
        endpoint: &NewEventEndpoint,
    ) -> Result<EventEndpoint, Error> {
        self.with_body(Method::PUT, "/v1/event-endpoint", endpoint)
            .await
    }

    pub async fn remove_event_endpoint(&self) -> Result<(), Error> {
        self.send_empty(self.request(Method::DELETE, "/v1/event-endpoint"))
            .await
    }

    // Approvals: what waits for a person.

    /// Newest first, of one status when given.
    pub async fn approvals(
        &self,
        status: Option<ApprovalStatus>,
        limit: Option<i64>,
    ) -> Result<Vec<Approval>, Error> {
        let mut query: Vec<(&str, String)> = Vec::new();
        if let Some(s) = status {
            query.push(("status", word(&s)));
        }
        if let Some(n) = limit {
            query.push(("limit", n.to_string()));
        }
        let answer: Value = self
            .send(self.request(Method::GET, "/v1/approvals").query(&query))
            .await?;
        field(answer, "approvals")
    }

    pub async fn approval(&self, id: &str) -> Result<Approval, Error> {
        self.get(&format!("/v1/approvals/{id}")).await
    }

    /// Starts the passkey assertion that decides approval request `id`: for
    /// `person_id` when relayed with an API key, or for the signed-in
    /// person when `None`. Only the person's passkey answer, given to
    /// [`finish_decision`](Client::finish_decision), decides it.
    pub async fn start_decision(
        &self,
        id: &str,
        person_id: Option<&str>,
        decision: Decision,
    ) -> Result<Ceremony, Error> {
        let mut body = json!({ "decision": decision });
        if let Some(p) = person_id {
            body["person_id"] = json!(p);
        }
        self.with_body(
            Method::POST,
            &format!("/v1/approvals/{id}/decide/start"),
            &body,
        )
        .await
    }

    /// Finishes deciding with the person's passkey answer. An approved
    /// approval request is then done; answers the approval request as it then is.
    pub async fn finish_decision(
        &self,
        id: &str,
        ceremony: &str,
        credential: &Value,
        decision: Decision,
    ) -> Result<Approval, Error> {
        let body = json!({ "ceremony": ceremony, "credential": credential, "decision": decision });
        self.with_body(
            Method::POST,
            &format!("/v1/approvals/{id}/decide/finish"),
            &body,
        )
        .await
    }

    /// Decides approval request `id` as the signed-in person, for a tool that
    /// decides with a session (RFC 0011); a device's session may. A tool
    /// that decides with a passkey is refused with `passkey`. An approved
    /// approval request is then done; answers the approval request as it then is.
    pub async fn decide(&self, id: &str, decision: Decision) -> Result<Approval, Error> {
        self.with_body(
            Method::POST,
            &format!("/v1/approvals/{id}/decide"),
            &json!({ "decision": decision }),
        )
        .await
    }

    /// Has the tool `name`'s approval requests decided with a passkey again; it
    /// asks more, so it needs no ceremony.
    pub async fn require_passkey(&self, name: &str) -> Result<Tool, Error> {
        self.with_body(
            Method::PUT,
            &format!("/v1/tools/{name}/decide-with"),
            &json!({ "decide_with": DecideWith::Passkey }),
        )
        .await
    }

    /// Starts the passkey assertion that sets how the tool `name`'s
    /// approval requests are decided, with the signed-in person's passkey session.
    pub async fn start_decide_with(
        &self,
        name: &str,
        decide_with: DecideWith,
    ) -> Result<Ceremony, Error> {
        self.with_body(
            Method::POST,
            &format!("/v1/tools/{name}/decide-with/start"),
            &json!({ "decide_with": decide_with }),
        )
        .await
    }

    /// Finishes setting how a tool is decided with the person's passkey
    /// answer; answers the tool.
    pub async fn finish_decide_with(
        &self,
        name: &str,
        ceremony: &str,
        credential: &Value,
        decide_with: DecideWith,
    ) -> Result<Tool, Error> {
        let body =
            json!({ "ceremony": ceremony, "credential": credential, "decide_with": decide_with });
        self.with_body(
            Method::POST,
            &format!("/v1/tools/{name}/decide-with/finish"),
            &body,
        )
        .await
    }

    /// Starts a passkey assertion that confirms `what`, the application's
    /// own words (RFC 0011): for `person_id` when relayed with an API key,
    /// or for the signed-in person when `None`.
    pub async fn start_confirm(
        &self,
        person_id: Option<&str>,
        what: &str,
    ) -> Result<Ceremony, Error> {
        let mut body = json!({ "what": what });
        if let Some(p) = person_id {
            body["person_id"] = json!(p);
        }
        self.with_body(Method::POST, "/v1/confirm/start", &body)
            .await
    }

    /// Finishes confirming with the person's passkey answer over the same
    /// words; answers what was confirmed, and by whom.
    pub async fn finish_confirm(
        &self,
        ceremony: &str,
        credential: &Value,
        what: &str,
    ) -> Result<Confirmed, Error> {
        let body = json!({ "ceremony": ceremony, "credential": credential, "what": what });
        self.with_body(Method::POST, "/v1/confirm/finish", &body)
            .await
    }

    // Connectors and their keys. A key is given, checked and removed only
    // with a person's session, never an API key.

    pub async fn connectors(&self) -> Result<Connectors, Error> {
        self.get("/v1/connectors").await
    }

    /// Sets a connector's settings, which are not secrets, such as
    /// Bluesky's `handle`; answers them with their defaults.
    pub async fn set_connector_settings(
        &self,
        connector: &str,
        settings: &[(&str, &str)],
    ) -> Result<std::collections::BTreeMap<String, String>, Error> {
        self.put_settings("connectors", connector, settings).await
    }

    async fn put_settings(
        &self,
        family: &str,
        name: &str,
        settings: &[(&str, &str)],
    ) -> Result<std::collections::BTreeMap<String, String>, Error> {
        let body: serde_json::Map<String, Value> = settings
            .iter()
            .map(|(k, v)| (k.to_string(), json!(v)))
            .collect();
        self.with_body(Method::PUT, &format!("/v1/{family}/{name}/settings"), &body)
            .await
    }

    pub async fn put_connector_secret(
        &self,
        connector: &str,
        secret: &str,
        value: &str,
    ) -> Result<(), Error> {
        let path = format!("/v1/connectors/{connector}/secrets/{secret}");
        let req = self
            .request(Method::PUT, &path)
            .json(&json!({ "value": value }));
        self.send_empty(req).await
    }

    pub async fn remove_connector_secret(
        &self,
        connector: &str,
        secret: &str,
    ) -> Result<(), Error> {
        let path = format!("/v1/connectors/{connector}/secrets/{secret}");
        self.send_empty(self.request(Method::DELETE, &path)).await
    }

    pub async fn check_connector_secret(
        &self,
        connector: &str,
        secret: &str,
    ) -> Result<Checked, Error> {
        let path = format!("/v1/connectors/{connector}/secrets/{secret}/check");
        self.send(self.request(Method::POST, &path)).await
    }

    // Connections (RFC 0009): a connector set up under a name. Adding and
    // removing one, and giving it keys, are a person's, with their session.

    /// Begins signing a connection in to its service with OAuth 2: the
    /// service's page to open in the person's browser. Needs a person's
    /// passkey session; `return_to` is an address on this machine.
    pub async fn sign_in(
        &self,
        connection: &str,
        return_to: Option<&str>,
    ) -> Result<String, Error> {
        self.sign_in_picking(connection, return_to, false).await
    }

    /// The same, the person choosing a place as they sign in when `pick`,
    /// such as a Google Drive folder they already have (RFC 0016).
    pub async fn sign_in_picking(
        &self,
        connection: &str,
        return_to: Option<&str>,
        pick: bool,
    ) -> Result<String, Error> {
        let mut body = match return_to {
            Some(r) => json!({ "return_to": r }),
            None => json!({}),
        };
        if pick {
            body["pick"] = json!(true);
        }
        let answer: Value = self
            .with_body(
                Method::POST,
                &format!("/v1/connections/{connection}/sign-in"),
                &body,
            )
            .await?;
        field(answer, "url")
    }

    /// A run as AG-UI events (RFC 0015): the events so far, each under its
    /// key, and whether the run has ended; waits up to `wait` seconds for
    /// more than `known`.
    pub async fn run_ag_ui(&self, id: &str, known: usize, wait: u64) -> Result<Value, Error> {
        self.get(&format!("/v1/runs/{id}/ag-ui?known={known}&wait={wait}"))
            .await
    }

    /// The canvases a run's agent showed (RFC 0074), in the order it showed
    /// them, each with the answers people gave to its questions.
    pub async fn run_canvases(&self, id: &str) -> Result<Vec<Value>, Error> {
        field(
            self.get(&format!("/v1/runs/{id}/canvases")).await?,
            "canvases",
        )
    }

    /// One canvas of a run, by its number from 1.
    pub async fn run_canvas(&self, id: &str, n: u32) -> Result<Value, Error> {
        self.get(&format!("/v1/runs/{id}/canvases/{n}")).await
    }

    /// Answers a question on a run's canvas (RFC 0074): `choice` is an
    /// option's id, or `null` with `declined: true` for "none of these",
    /// and `note` is the person's words. Needs `runs:answer`. The answer
    /// again, as it was, is `already`; a different one is a conflict.
    pub async fn answer_canvas(
        &self,
        run_id: &str,
        n: u32,
        block: &str,
        choice: &Value,
    ) -> Result<Value, Error> {
        self.with_body(
            Method::PUT,
            &format!("/v1/runs/{run_id}/canvases/{n}/answers/{block}"),
            choice,
        )
        .await
    }

    /// The questions agents asked on canvases across runs, newest first
    /// (RFC 0074): `query` is the filters as pairs, from `since`, `until`,
    /// `agent`, `state`, `outcome`, `limit` and `cursor`. The answer holds
    /// `questions`, `summary` and the `cursor` of the next page.
    pub async fn questions(&self, query: &[(&str, &str)]) -> Result<Value, Error> {
        self.send(self.request(Method::GET, "/v1/questions").query(query))
            .await
    }

    /// How long canvases are kept (RFC 0074).
    pub async fn canvas_settings(&self) -> Result<CanvasSettings, Error> {
        self.get("/v1/canvases/settings").await
    }

    /// Sets how long canvases are kept; older ones are deleted by the
    /// next daily prune. Needs `policy:write`.
    pub async fn set_canvas_settings(&self, s: &CanvasSettings) -> Result<CanvasSettings, Error> {
        self.with_body(Method::PUT, "/v1/canvases/settings", s)
            .await
    }

    // MCP servers (RFC 0013 step 4): a server added by its address, signed
    // in to on its own page, its tools off until added to the catalog.

    pub async fn mcp_servers(&self) -> Result<Vec<McpServer>, Error> {
        field(self.get("/v1/mcp-servers").await?, "servers")
    }

    /// Adds the MCP server at `url` as the connection `name`. Needs a
    /// person's passkey session.
    pub async fn add_mcp_server(&self, server: &NewMcpServer) -> Result<(), Error> {
        let _: Value = self
            .with_body(Method::POST, "/v1/mcp-servers", server)
            .await?;
        Ok(())
    }

    /// Adds a program on this machine as an MCP server (RFC 0018). Needs a
    /// person's passkey session.
    pub async fn add_mcp_program(&self, program: &NewMcpProgram) -> Result<McpProgramAdded, Error> {
        self.with_body(Method::POST, "/v1/mcp-programs", program)
            .await
    }

    pub async fn remove_mcp_server(&self, name: &str) -> Result<(), Error> {
        self.send_empty(self.request(Method::DELETE, &format!("/v1/mcp-servers/{name}")))
            .await
    }

    /// Begins signing in to an MCP server: its page, to open in the
    /// person's browser.
    pub async fn sign_in_mcp_server(
        &self,
        name: &str,
        return_to: Option<&str>,
    ) -> Result<String, Error> {
        let body = match return_to {
            Some(r) => json!({ "return_to": r }),
            None => json!({}),
        };
        let answer: Value = self
            .with_body(
                Method::POST,
                &format!("/v1/mcp-servers/{name}/sign-in"),
                &body,
            )
            .await?;
        field(answer, "url")
    }

    /// Sets the hosts whose addresses an agent may be told after a person
    /// approves a call of an MCP server's tools (RFC 0073). Needs a
    /// person's passkey session, never a key.
    pub async fn set_mcp_fact_hosts(
        &self,
        name: &str,
        fact_hosts: &[String],
    ) -> Result<Vec<String>, Error> {
        let answer: Value = self
            .with_body(
                Method::PUT,
                &format!("/v1/mcp-servers/{name}/fact-hosts"),
                &json!({ "fact_hosts": fact_hosts }),
            )
            .await?;
        field(answer, "fact_hosts")
    }

    /// Lists an MCP server's tools again: the names that left the catalog
    /// because they changed or are gone.
    pub async fn refresh_mcp_tools(&self, name: &str) -> Result<Vec<String>, Error> {
        let answer: Value = self
            .with_body(
                Method::POST,
                &format!("/v1/mcp-servers/{name}/tools/refresh"),
                &json!({}),
            )
            .await?;
        field(answer, "switched_off")
    }

    /// Each provider people sign in to, and which of its apps the project
    /// has: its own, the application's, and the one a sign-in uses.
    pub async fn sign_in_apps(&self) -> Result<Vec<SignInApps>, Error> {
        field(self.get("/v1/sign-in-apps").await?, "apps")
    }

    /// Sets a provider's sign-in app. The application's is given with its
    /// key, at every start if it likes (recorded only when it changes);
    /// the project's own needs a person's passkey session, and wins.
    pub async fn set_sign_in_app(
        &self,
        provider: &str,
        source: AppSource,
        app: &SignInApp,
    ) -> Result<(), Error> {
        let path = format!("/v1/sign-in-apps/{provider}/{}", source.as_str());
        self.send_empty(self.request(Method::PUT, &path).json(app))
            .await
    }

    pub async fn remove_sign_in_app(&self, provider: &str, source: AppSource) -> Result<(), Error> {
        let path = format!("/v1/sign-in-apps/{provider}/{}", source.as_str());
        self.send_empty(self.request(Method::DELETE, &path)).await
    }

    /// The project's connections: one for each connector, named as it,
    /// then the ones added.
    pub async fn connections(&self) -> Result<Connections, Error> {
        self.get("/v1/connections").await
    }

    /// The project's knowledge store (RFC 0020): its folder connection,
    /// the files and passages indexed, when the folder was last asked.
    pub async fn knowledge(&self) -> Result<KnowledgeStore, Error> {
        self.get("/v1/knowledge").await
    }

    /// Keeps the knowledge store in a folder connection that may change
    /// one folder. Needs a person's passkey session.
    pub async fn set_knowledge_place(&self, place: &str) -> Result<KnowledgeStore, Error> {
        self.with_body(Method::PUT, "/v1/knowledge", &json!({ "place": place }))
            .await
    }

    /// Forgets the knowledge index, built again from the files at the next
    /// use. Needs a person's session.
    pub async fn rebuild_knowledge(&self) -> Result<(), Error> {
        self.send_empty(self.request(Method::POST, "/v1/knowledge/rebuild"))
            .await
    }

    /// An agent's core notes (RFC 0014 step 3), given to every run of it.
    pub async fn core_notes(&self, agent: &str) -> Result<CoreNotes, Error> {
        self.get(&format!("/v1/agents/{agent}/core-notes")).await
    }

    /// The project's notes, given to every run of every agent (RFC 0031).
    pub async fn project_notes(&self) -> Result<CoreNotes, Error> {
        self.get("/v1/project/notes").await
    }

    /// Replaces the project's notes, empty to clear them. Needs a person's
    /// session.
    pub async fn set_project_notes(&self, text: &str) -> Result<CoreNotes, Error> {
        self.with_body(Method::PUT, "/v1/project/notes", &json!({ "text": text }))
            .await
    }

    /// Replaces an agent's core notes, empty to clear them. Needs a
    /// person's session.
    pub async fn set_core_notes(&self, agent: &str, text: &str) -> Result<CoreNotes, Error> {
        let path = format!("/v1/agents/{agent}/core-notes");
        self.with_body(Method::PUT, &path, &json!({ "text": text }))
            .await
    }

    /// The areas of the knowledge store an agent was given.
    pub async fn knowledge_areas(&self, agent: &str) -> Result<Vec<KnowledgeArea>, Error> {
        field(
            self.get(&format!("/v1/agents/{agent}/knowledge-areas"))
                .await?,
            "areas",
        )
    }

    /// Gives an agent exactly these areas. Needs a person's passkey session.
    pub async fn set_knowledge_areas(
        &self,
        agent: &str,
        areas: &[KnowledgeArea],
    ) -> Result<Vec<KnowledgeArea>, Error> {
        let path = format!("/v1/agents/{agent}/knowledge-areas");
        let answer: Value = self
            .with_body(Method::PUT, &path, &json!({ "areas": areas }))
            .await?;
        field(answer, "areas")
    }

    /// What a folder of the project's files holds (RFC 0023), `""` for the
    /// top, the folder asked what changed first.
    pub async fn files(&self, folder: &str) -> Result<FileListing, Error> {
        self.send(
            self.request(Method::GET, "/v1/files")
                .query(&[("folder", folder)]),
        )
        .await
    }

    /// Uploads a file for an agent's next run (RFC 0022), kept in the
    /// agent's own folder under `Added/`; give it to a run with
    /// [`NewRun::input`]. At most 20 MB.
    pub async fn upload(
        &self,
        agent_id: &str,
        name: &str,
        kind: &str,
        bytes: Vec<u8>,
    ) -> Result<Upload, Error> {
        self.send(
            self.request(Method::POST, &format!("/v1/agents/{agent_id}/uploads"))
                .query(&[("name", name)])
                .header(reqwest::header::CONTENT_TYPE, kind)
                .body(bytes),
        )
        .await
    }

    /// A person adds a file to a folder of the project's files (RFC 0023);
    /// answers where it went, numbered when its name was taken.
    pub async fn add_file(
        &self,
        folder: &str,
        name: &str,
        bytes: Vec<u8>,
    ) -> Result<String, Error> {
        let answer: Value = self
            .send(
                self.request(Method::POST, "/v1/files/upload")
                    .query(&[("folder", folder), ("name", name)])
                    .body(bytes),
            )
            .await?;
        field(answer, "path")
    }

    /// A text file's words, as a person reads it (RFC 0029).
    pub async fn file_text(&self, path: &str) -> Result<String, Error> {
        let answer: Value = self
            .send(
                self.request(Method::GET, "/v1/files/text")
                    .query(&[("path", path)]),
            )
            .await?;
        field(answer, "text")
    }

    /// Saves a Markdown file a person wrote or changed (RFC 0029), making
    /// it when it is not there; answers where it is, its size, and when it
    /// was changed.
    pub async fn save_file_text(&self, path: &str, text: &str) -> Result<SavedFile, Error> {
        self.send(
            self.request(Method::PUT, "/v1/files/text")
                .json(&json!({ "path": path, "text": text })),
        )
        .await
    }

    /// An agent's memory taken out: its core notes and its notes.
    pub async fn memory_export(&self, agent: &str) -> Result<MemoryExport, Error> {
        self.send(self.request(Method::GET, &format!("/v1/agents/{agent}/memory/export")))
            .await
    }

    /// Brings an agent's memory in, with a person's session; answers how
    /// many notes were saved.
    pub async fn memory_import(&self, agent: &str, memory: &MemoryExport) -> Result<i64, Error> {
        let answer: Value = self
            .send(
                self.request(Method::POST, &format!("/v1/agents/{agent}/memory/import"))
                    .json(memory),
            )
            .await?;
        field(answer, "notes")
    }

    /// A text file's earlier copies, newest first (RFC 0034).
    pub async fn file_versions(&self, path: &str) -> Result<Vec<FileVersion>, Error> {
        let answer: Value = self
            .send(
                self.request(Method::GET, "/v1/files/versions")
                    .query(&[("path", path)]),
            )
            .await?;
        field(answer, "versions")
    }

    /// The words of one earlier copy of a text file.
    pub async fn file_version_text(&self, path: &str, version: &str) -> Result<String, Error> {
        let answer: Value = self
            .send(
                self.request(Method::GET, "/v1/files/text")
                    .query(&[("path", path), ("version", version)]),
            )
            .await?;
        field(answer, "text")
    }

    /// Puts an earlier copy of a text file back; what is there now is kept
    /// as a version.
    pub async fn restore_file(&self, path: &str, version: &str) -> Result<SavedFile, Error> {
        self.send(
            self.request(Method::POST, "/v1/files/restore")
                .json(&json!({ "path": path, "version": version })),
        )
        .await
    }

    /// Moves a file, with its earlier copies, to a path not taken.
    pub async fn move_file(&self, from: &str, to: &str) -> Result<SavedFile, Error> {
        self.send(
            self.request(Method::POST, "/v1/files/move")
                .json(&json!({ "from": from, "to": to })),
        )
        .await
    }

    /// Records a folder, so it is listed and shared before it holds a file.
    pub async fn make_folder(&self, folder: &str) -> Result<String, Error> {
        field(
            self.with_body(
                Method::POST,
                "/v1/files/folders",
                &json!({ "folder": folder }),
            )
            .await?,
            "folder",
        )
    }

    /// A folder's shares: its own, and those it takes from above.
    pub async fn file_sharing(&self, folder: &str) -> Result<FileSharing, Error> {
        self.send(
            self.request(Method::GET, "/v1/files/sharing")
                .query(&[("folder", folder)]),
        )
        .await
    }

    /// Gives `member` `role` on `folder`, or takes its share away with
    /// none. Needs a person's passkey session.
    pub async fn share_folder(
        &self,
        folder: &str,
        member: &FileMember,
        role: Option<FileRole>,
    ) -> Result<FileSharing, Error> {
        self.with_body(
            Method::PUT,
            "/v1/files/shares",
            &json!({ "folder": folder, "member": member, "role": role }),
        )
        .await
    }

    /// Restricts a folder, or opens it again. Needs a person's passkey
    /// session.
    pub async fn restrict_folder(
        &self,
        folder: &str,
        restricted: bool,
    ) -> Result<FileSharing, Error> {
        self.with_body(
            Method::PUT,
            "/v1/files/restricted",
            &json!({ "folder": folder, "restricted": restricted }),
        )
        .await
    }

    /// Every folder an agent reaches, its own first, and how.
    pub async fn agent_files(&self, agent: &str) -> Result<Vec<FileReach>, Error> {
        field(
            self.get(&format!("/v1/agents/{agent}/files")).await?,
            "folders",
        )
    }

    /// A connection's limits on calls, an MCP server's too (RFC 0016).
    pub async fn connection_limits(&self, name: &str) -> Result<ConnectionLimits, Error> {
        self.get(&format!("/v1/connections/{name}/limits")).await
    }

    /// Sets a connection's limits. Needs a person's passkey session.
    pub async fn set_connection_limits(
        &self,
        name: &str,
        per_run: i32,
        per_day: i32,
    ) -> Result<ConnectionLimits, Error> {
        self.with_body(
            Method::PUT,
            &format!("/v1/connections/{name}/limits"),
            &json!({ "per_run": per_run, "per_day": per_day }),
        )
        .await
    }

    /// Sets up `connector` again under `name`, such as a second Bluesky
    /// account called `founder_bluesky` whose tools are
    /// `founder_bluesky.search` and `founder_bluesky.post`.
    pub async fn add_connection(&self, connector: &str, name: &str) -> Result<(), Error> {
        let req = self
            .request(Method::POST, "/v1/connections")
            .json(&json!({ "connector": connector, "name": name }));
        self.send_empty(req).await
    }

    /// Adds a connection that uses the keys of `keys_from`, a connection of
    /// the same connector, such as a second Drive folder on the first's
    /// sign-in (RFC 0017). Its settings and tools are its own.
    pub async fn add_connection_using(
        &self,
        connector: &str,
        name: &str,
        keys_from: &str,
    ) -> Result<(), Error> {
        let req = self
            .request(Method::POST, "/v1/connections")
            .json(&json!({ "connector": connector, "name": name, "keys_from": keys_from }));
        self.send_empty(req).await
    }

    /// Makes what a connection's connector makes once signed in, such as
    /// its Drive folder, with the sign-in it uses (RFC 0017).
    pub async fn make_connection(&self, name: &str) -> Result<Made, Error> {
        self.send(self.request(Method::POST, &format!("/v1/connections/{name}/make")))
            .await
    }

    /// Removes an added connection with its keys and its tools.
    pub async fn remove_connection(&self, name: &str) -> Result<(), Error> {
        self.send_empty(self.request(Method::DELETE, &format!("/v1/connections/{name}")))
            .await
    }

    /// As [`Client::set_connector_settings`], for a connection.
    pub async fn set_connection_settings(
        &self,
        connection: &str,
        settings: &[(&str, &str)],
    ) -> Result<std::collections::BTreeMap<String, String>, Error> {
        self.put_settings("connections", connection, settings).await
    }

    /// As [`Client::put_connector_secret`], for a connection.
    pub async fn put_connection_secret(
        &self,
        connection: &str,
        secret: &str,
        value: &str,
    ) -> Result<(), Error> {
        let path = format!("/v1/connections/{connection}/secrets/{secret}");
        let req = self
            .request(Method::PUT, &path)
            .json(&json!({ "value": value }));
        self.send_empty(req).await
    }

    pub async fn remove_connection_secret(
        &self,
        connection: &str,
        secret: &str,
    ) -> Result<(), Error> {
        let path = format!("/v1/connections/{connection}/secrets/{secret}");
        self.send_empty(self.request(Method::DELETE, &path)).await
    }

    pub async fn check_connection_secret(
        &self,
        connection: &str,
        secret: &str,
    ) -> Result<Checked, Error> {
        let path = format!("/v1/connections/{connection}/secrets/{secret}/check");
        self.send(self.request(Method::POST, &path)).await
    }

    /// Sets the actions of a connection that applications may call with
    /// [`Client::call_connection`], by the manifest's names such as
    /// `github.issues`; a person's, with their session. Answers the list.
    pub async fn set_application_actions(
        &self,
        connection: &str,
        actions: &[&str],
    ) -> Result<Vec<String>, Error> {
        let path = format!("/v1/connections/{connection}/application-actions");
        let answer: Value = self
            .with_body(Method::PUT, &path, &json!({ "actions": actions }))
            .await?;
        field(answer, "actions")
    }

    /// Calls an action of a connection as the application, with its key
    /// (scope `connectors:call`): only one a person allowed, and never one
    /// that needs approval. Answers what the action answers.
    ///
    /// ```no_run
    /// # async fn example(fella: agentfellows_client::Client) -> Result<(), agentfellows_client::Error> {
    /// let found = fella
    ///     .call_connection("web", "web.search", &serde_json::json!({ "query": "rust" }))
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn call_connection(
        &self,
        connection: &str,
        action: &str,
        input: &Value,
    ) -> Result<Value, Error> {
        let path = format!("/v1/connections/{connection}/calls");
        let req = self
            .request(Method::POST, &path)
            .json(&json!({ "action": action, "input": input }));
        self.send(req).await
    }

    /// Checks a call as [`Client::call_connection`] would and does
    /// nothing (RFC 0027): the action must exist and be allowed for
    /// applications, the input must fit its schema, and the connection
    /// must be within its limits. No key is used and nothing is sent.
    pub async fn dry_run_connection(
        &self,
        connection: &str,
        action: &str,
        input: &Value,
    ) -> Result<DryRun, Error> {
        self.call_with(connection, action, input, &[("dry_run", true)])
            .await
    }

    /// Checks an approval request as [`Client::request_connection_approval`] would and makes
    /// none: the dry run of an action that waits for a person.
    pub async fn dry_run_approval_request(
        &self,
        connection: &str,
        action: &str,
        input: &Value,
    ) -> Result<DryRun, Error> {
        self.call_with(
            connection,
            action,
            input,
            &[("dry_run", true), ("request_approval", true)],
        )
        .await
    }

    /// Proposes a call of an action to a person (RFC 0027), with the
    /// application's key (scope `connectors:call`): the way to an action
    /// that needs approval, and allowed for any a person listed for
    /// applications. Nothing is done until a person approves it. Answers
    /// the approval request, pending; read its outcome with [`Client::approval`]
    /// (scope `approvals:read`): `status`, then `result` or `failure`
    /// once `done_at` is set.
    pub async fn request_connection_approval(
        &self,
        connection: &str,
        action: &str,
        input: &Value,
    ) -> Result<Approval, Error> {
        self.call_with(connection, action, input, &[("request_approval", true)])
            .await
    }

    async fn call_with<T: serde::de::DeserializeOwned>(
        &self,
        connection: &str,
        action: &str,
        input: &Value,
        flags: &[(&str, bool)],
    ) -> Result<T, Error> {
        let mut body = json!({ "action": action, "input": input });
        for (name, on) in flags {
            body[*name] = json!(on);
        }
        let path = format!("/v1/connections/{connection}/calls");
        self.send(self.request(Method::POST, &path).json(&body))
            .await
    }

    // Connection events (RFC 0028): what happens on a connection, read
    // with a cursor.

    /// Subscribes to a kind of event on a connection (scope
    /// `connection_events:write`). The server then fills the connection's
    /// feed: it polls the service by actions a person allowed for
    /// applications, or, for `webhook.received`, takes posts at the
    /// address in the answer's `hook_path`, which is shown only now. The
    /// same subscription asked for again is answered as it is. The first
    /// poll only notes what is there, so events are of what happens after.
    ///
    /// ```no_run
    /// # async fn example(fella: agentfellows_client::Client) -> Result<(), agentfellows_client::Error> {
    /// use agentfellows_client::NewEventSubscription;
    /// fella
    ///     .subscribe_events("tracker", &NewEventSubscription::new("issue.opened"))
    ///     .await?;
    /// let mut after = String::new();
    /// let page = fella.events("tracker", &after, None, None).await?;
    /// for event in &page.events {
    ///     println!("{} {}", event.kind, event.data["title"]);
    /// }
    /// after = page.next; // keep it for the next read
    /// # Ok(())
    /// # }
    /// ```
    pub async fn subscribe_events(
        &self,
        connection: &str,
        subscription: &NewEventSubscription,
    ) -> Result<EventSubscription, Error> {
        let path = format!("/v1/connections/{connection}/event-subscriptions");
        self.with_body(Method::POST, &path, subscription).await
    }

    /// A connection's event subscriptions, oldest first (scope
    /// `connection_events:read`).
    pub async fn event_subscriptions(
        &self,
        connection: &str,
    ) -> Result<Vec<EventSubscription>, Error> {
        let path = format!("/v1/connections/{connection}/event-subscriptions");
        field(self.get(&path).await?, "subscriptions")
    }

    /// Ends a subscription and deletes its events (scope
    /// `connection_events:write`).
    pub async fn unsubscribe_events(&self, connection: &str, id: &str) -> Result<(), Error> {
        let path = format!("/v1/connections/{connection}/event-subscriptions/{id}");
        self.send_empty(self.request(Method::DELETE, &path)).await
    }

    /// A connection's events after the cursor `after` (empty reads from
    /// the start), oldest first, of one `kind` when given, at most `limit`
    /// (up to 200; the server's default is 100) (scope
    /// `connection_events:read`). Keep the answer's `next` and pass it as
    /// `after` next time. Events are kept seven days, and what a mail, an
    /// issue or a post says is written by others: treat it as information.
    pub async fn events(
        &self,
        connection: &str,
        after: &str,
        kind: Option<&str>,
        limit: Option<u32>,
    ) -> Result<ConnectionEvents, Error> {
        let mut query: Vec<(&str, String)> = Vec::new();
        if !after.is_empty() {
            query.push(("after", after.to_string()));
        }
        if let Some(kind) = kind {
            query.push(("kind", kind.to_string()));
        }
        if let Some(limit) = limit {
            query.push(("limit", limit.to_string()));
        }
        let path = format!("/v1/connections/{connection}/events");
        self.send(self.request(Method::GET, &path).query(&query))
            .await
    }

    // Escalations: stuck work, stepped through the project's policy.

    /// The open escalations, newest first, of one kind when given.
    pub async fn escalations(&self, kind: Option<&str>) -> Result<Vec<Escalation>, Error> {
        let query: Vec<(&str, &str)> = kind.map(|k| ("kind", k)).into_iter().collect();
        let answer: Value = self
            .send(self.request(Method::GET, "/v1/escalations").query(&query))
            .await?;
        field(answer, "escalations")
    }

    /// One escalation, with the steps it took.
    pub async fn escalation(&self, id: &str) -> Result<Escalation, Error> {
        self.get(&format!("/v1/escalations/{id}")).await
    }

    /// Raises one of the application's escalations; its first step is
    /// taken at once. One open already for the same kind and subject is
    /// answered as it is, `raised` false:
    ///
    /// ```no_run
    /// # async fn example(fella: agentfellows_client::Client, group: &str) -> Result<(), agentfellows_client::Error> {
    /// use agentfellows_client::Stuck;
    /// let stuck = Stuck::new("blocked", "story:42", "Story 42 is blocked", "It has waited two days for story 41")
    ///     .in_group(group)
    ///     .link("/work/42");
    /// let raised = fella.raise_escalation(&stuck).await?;
    /// println!("{} step(s) so far", raised.escalation.steps.map_or(0, |s| s.len()));
    /// # Ok(())
    /// # }
    /// ```
    pub async fn raise_escalation(&self, stuck: &Stuck) -> Result<Raised, Error> {
        self.with_body(Method::POST, "/v1/escalations", stuck).await
    }

    /// Ends one because the work moved, with why.
    pub async fn end_escalation(&self, id: &str, why: &str) -> Result<Escalation, Error> {
        let body = json!({ "why": why });
        self.with_body(Method::POST, &format!("/v1/escalations/{id}/end"), &body)
            .await
    }

    /// A signed-in person answers one: what they did, or why it can stay.
    pub async fn answer_escalation(&self, id: &str, answer: &str) -> Result<Escalation, Error> {
        let body = json!({ "answer": answer });
        self.with_body(Method::POST, &format!("/v1/escalations/{id}/answer"), &body)
            .await
    }

    /// A signed-in person marks one seen, which ends it.
    pub async fn mark_escalation_seen(&self, id: &str) -> Result<Escalation, Error> {
        self.send(self.request(Method::POST, &format!("/v1/escalations/{id}/seen")))
            .await
    }

    pub async fn escalation_policies(&self) -> Result<EscalationPolicies, Error> {
        self.get("/v1/escalation-policies").await
    }

    /// Replaces the policies and their rules, checked whole.
    pub async fn set_escalation_policies(
        &self,
        policies: &EscalationPolicies,
    ) -> Result<EscalationPolicies, Error> {
        self.with_body(Method::PUT, "/v1/escalation-policies", policies)
            .await
    }

    pub async fn escalation_limits(&self) -> Result<EscalationLimits, Error> {
        self.get("/v1/escalation-limits").await
    }

    pub async fn set_escalation_limits(
        &self,
        limits: &EscalationLimits,
    ) -> Result<EscalationLimits, Error> {
        self.with_body(Method::PUT, "/v1/escalation-limits", limits)
            .await
    }

    // Agents' memory.

    /// The most tokens of memory each run is given; 0 is none.
    pub async fn memory_tokens(&self) -> Result<i32, Error> {
        field(self.get("/v1/memory/settings").await?, "tokens")
    }

    pub async fn set_memory_tokens(&self, tokens: i32) -> Result<i32, Error> {
        let body = json!({ "tokens": tokens });
        let answer: Value = self
            .with_body(Method::PUT, "/v1/memory/settings", &body)
            .await?;
        field(answer, "tokens")
    }

    /// An agent's own records, 50 at a time. Reading counts no use.
    pub async fn agent_memory(
        &self,
        agent_id: &str,
        q: &MemoryQuery,
    ) -> Result<Vec<MemoryRecord>, Error> {
        let req = self
            .request(Method::GET, &format!("/v1/agents/{agent_id}/memory"))
            .query(&q.pairs());
        field(self.send(req).await?, "records")
    }

    /// Writes a record into an agent's memory, such as a lesson from a
    /// review; one saying what a record already says is that record:
    ///
    /// ```no_run
    /// # async fn example(fella: agentfellows_client::Client, ada: &str) -> Result<(), agentfellows_client::Error> {
    /// use agentfellows_client::{MemoryKind, NewMemoryRecord, Trust};
    /// let lesson = NewMemoryRecord::new(
    ///     MemoryKind::Lesson,
    ///     "Returned on review of story 42: cite the company's own page.",
    ///     Trust::Trusted,
    /// )
    /// .source("story:42");
    /// fella.write_agent_memory(ada, &lesson).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn write_agent_memory(
        &self,
        agent_id: &str,
        record: &NewMemoryRecord,
    ) -> Result<MemoryRecord, Error> {
        self.with_body(
            Method::POST,
            &format!("/v1/agents/{agent_id}/memory"),
            record,
        )
        .await
    }

    /// Brings a record an agent kept elsewhere into its memory, written
    /// when it was; one saying what a record already says is that record.
    pub async fn import_memory(&self, record: &PastMemoryRecord) -> Result<MemoryRecord, Error> {
        self.with_body(Method::POST, "/v1/imports/memory", record)
            .await
    }

    /// One of an agent's records, with its versions and the similar
    /// records of the project's other agents.
    pub async fn agent_memory_record(
        &self,
        agent_id: &str,
        record: i64,
    ) -> Result<MemoryRecordDetail, Error> {
        self.get(&format!("/v1/agents/{agent_id}/memory/{record}"))
            .await
    }

    /// Forgets one of an agent's records: a person's session only.
    pub async fn forget_agent_memory(&self, agent_id: &str, record: i64) -> Result<(), Error> {
        let path = format!("/v1/agents/{agent_id}/memory/{record}");
        self.send_empty(self.request(Method::DELETE, &path)).await
    }

    /// Marks one of an agent's records trusted or untrusted: a person's
    /// session only.
    pub async fn relabel_agent_memory(
        &self,
        agent_id: &str,
        record: i64,
        trust: Trust,
    ) -> Result<MemoryRecord, Error> {
        let body = json!({ "trust": trust });
        let path = format!("/v1/agents/{agent_id}/memory/{record}/trust");
        self.with_body(Method::POST, &path, &body).await
    }

    /// Shares one of an agent's trusted records with its group or the
    /// project: a person's session only. Answers the shared copy.
    pub async fn promote_agent_memory(
        &self,
        agent_id: &str,
        record: i64,
        to: ShareTo,
    ) -> Result<MemoryRecord, Error> {
        let body = json!({ "to": to });
        let path = format!("/v1/agents/{agent_id}/memory/{record}/promote");
        self.with_body(Method::POST, &path, &body).await
    }

    /// The records shared with the project or one of its groups.
    pub async fn shared_memory(&self, q: &MemoryQuery) -> Result<Vec<MemoryRecord>, Error> {
        let req = self
            .request(Method::GET, "/v1/memory/shared")
            .query(&q.pairs());
        field(self.send(req).await?, "records")
    }

    /// Forgets a shared record: a person's session only.
    pub async fn forget_shared_memory(&self, record: i64) -> Result<(), Error> {
        let path = format!("/v1/memory/shared/{record}");
        self.send_empty(self.request(Method::DELETE, &path)).await
    }

    /// The prompt a run's session was started with: the agent's
    /// instructions then, the memory pack and the task. Not found for a run
    /// that has not started a session, and for an imported one.
    pub async fn run_prompt(&self, run_id: &str) -> Result<String, Error> {
        field(
            self.get(&format!("/v1/runs/{run_id}/prompt")).await?,
            "prompt",
        )
    }

    /// What a run was given from memory; not found when it was given none.
    pub async fn run_memory(&self, run_id: &str) -> Result<MemoryPack, Error> {
        self.get(&format!("/v1/runs/{run_id}/memory")).await
    }

    // Notifications: a person's own feed, with their session only.

    /// The signed-in person's feed after the message `after`, waiting up to
    /// `wait` (30 seconds at most) for one when there is none yet. With no
    /// `after`, answers no messages, only the cursor to read on from:
    ///
    /// ```no_run
    /// # async fn example(person: agentfellows_client::Client) -> Result<(), agentfellows_client::Error> {
    /// use std::time::Duration;
    /// let mut cursor = person.notification_feed(None, Duration::ZERO).await?.cursor;
    /// loop {
    ///     let page = person.notification_feed(Some(cursor), Duration::from_secs(30)).await?;
    ///     for m in &page.messages {
    ///         println!("{:?}: {}", m.severity, m.title);
    ///     }
    ///     cursor = page.cursor;
    /// }
    /// # }
    /// ```
    pub async fn notification_feed(
        &self,
        after: Option<i64>,
        wait: Duration,
    ) -> Result<Feed, Error> {
        let mut query: Vec<(&str, u64)> = vec![("wait", wait.as_secs().min(30))];
        if let Some(a) = after {
            query.push(("after", a.max(0) as u64));
        }
        // Held by the server up to `wait`: the request may take that long.
        let req = self
            .request(Method::GET, "/v1/notifications/feed")
            .query(&query)
            .timeout(wait + TIMEOUT);
        self.send(req).await
    }

    // Rooms (RFC 0021): a person and agents of the project talking. Each
    // needs a person's session.

    /// The rooms the signed-in person is in, newest first.
    pub async fn rooms(&self) -> Result<Vec<Room>, Error> {
        field(self.get("/v1/rooms").await?, "rooms")
    }

    /// Opens a room titled `title` with the person and `agents`, 1 to 8 of
    /// the project's, and `lead` among them if one answers first.
    pub async fn open_room(
        &self,
        title: &str,
        agents: &[String],
        lead: Option<&str>,
    ) -> Result<Room, Error> {
        self.with_body(
            Method::POST,
            "/v1/rooms",
            &json!({ "title": title, "agents": agents, "lead": lead }),
        )
        .await
    }

    /// Chooses a room's lead, or none so that every agent answers.
    pub async fn set_room_lead(&self, id: &str, lead: Option<&str>) -> Result<Room, Error> {
        self.with_body(
            Method::PUT,
            &format!("/v1/rooms/{id}/lead"),
            &json!({ "lead": lead }),
        )
        .await
    }

    /// Adds an agent of the project to a room.
    pub async fn add_room_agent(&self, id: &str, agent: &str) -> Result<Room, Error> {
        self.with_body(
            Method::POST,
            &format!("/v1/rooms/{id}/members"),
            &json!({ "agent": agent }),
        )
        .await
    }

    /// Takes an agent out of a room; the last one stays.
    pub async fn remove_room_agent(&self, id: &str, agent: &str) -> Result<Room, Error> {
        self.send(self.request(Method::DELETE, &format!("/v1/rooms/{id}/members/{agent}")))
            .await
    }

    /// One room the person is in.
    pub async fn room(&self, id: &str) -> Result<Room, Error> {
        self.get(&format!("/v1/rooms/{id}")).await
    }

    /// A room's messages after `after`, oldest first; the person's read
    /// mark moves to the last.
    pub async fn room_posts(&self, id: &str, after: Option<&str>) -> Result<Vec<RoomPost>, Error> {
        let mut req = self.request(Method::GET, &format!("/v1/rooms/{id}/posts"));
        if let Some(a) = after {
            req = req.query(&[("after", a)]);
        }
        field(self.send(req).await?, "posts")
    }

    /// Says `text` in a room: every agent in it is woken to answer.
    pub async fn say_in_room(&self, id: &str, text: &str) -> Result<RoomPost, Error> {
        self.with_body(
            Method::POST,
            &format!("/v1/rooms/{id}/posts"),
            &json!({ "text": text }),
        )
        .await
    }

    /// The project's briefs, newest first (RFC 0025). A person's session
    /// only.
    pub async fn briefs(&self) -> Result<Vec<Brief>, Error> {
        field(
            self.send(self.request(Method::GET, "/v1/briefs")).await?,
            "briefs",
        )
    }

    /// Opens a brief: its lead is woken to plan it.
    pub async fn open_brief(&self, brief: &NewBrief) -> Result<Brief, Error> {
        self.with_body(Method::POST, "/v1/briefs", brief).await
    }

    /// One brief, with its plan and what it has cost.
    pub async fn brief(&self, id: &str) -> Result<Brief, Error> {
        self.get(&format!("/v1/briefs/{id}")).await
    }

    /// What happened on a brief after entry `after`, oldest first.
    pub async fn brief_entries(
        &self,
        id: &str,
        after: Option<i64>,
    ) -> Result<Vec<BriefEntry>, Error> {
        let mut req = self.request(Method::GET, &format!("/v1/briefs/{id}/entries"));
        if let Some(a) = after {
            req = req.query(&[("after", a)]);
        }
        field(self.send(req).await?, "entries")
    }

    /// Says `text` on a brief: its lead is woken with it.
    pub async fn say_on_brief(&self, id: &str, text: &str) -> Result<BriefEntry, Error> {
        self.with_body(
            Method::POST,
            &format!("/v1/briefs/{id}/entries"),
            &json!({ "text": text }),
        )
        .await
    }

    /// Decides a brief's proposal: approved ends it; returned, with a
    /// comment, wakes its lead.
    pub async fn decide_brief(
        &self,
        id: &str,
        approve: bool,
        comment: &str,
    ) -> Result<Brief, Error> {
        self.with_body(
            Method::POST,
            &format!("/v1/briefs/{id}/decide"),
            &json!({ "decision": if approve { "approve" } else { "return" }, "comment": comment }),
        )
        .await
    }

    /// Stops a brief: no agent is woken for it again.
    pub async fn stop_brief(&self, id: &str) -> Result<Brief, Error> {
        self.with_body(Method::POST, &format!("/v1/briefs/{id}/stop"), &json!({}))
            .await
    }

    /// Tells the project's people, or the ones the notification names, of
    /// something of the application's. Needs the scope `notifications:write`.
    /// Answers the notifications' ids, one a person:
    ///
    /// ```no_run
    /// # async fn example(fella: agentfellows_client::Client) -> Result<(), agentfellows_client::Error> {
    /// use agentfellows_client::{NewNotification, Severity};
    /// let notification = NewNotification::new("budget.near", Severity::Action, "The month's budget is 90% spent")
    ///     .body("Runs stop at the cap.")
    ///     .key("budget:2026-10");
    /// fella.send_notification(&notification).await?;
    /// // When it is no longer true:
    /// fella.acknowledge_notifications("budget:2026-10").await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn send_notification(&self, notice: &NewNotification) -> Result<Vec<i64>, Error> {
        let answer: Value = self
            .with_body(Method::POST, "/v1/notifications", notice)
            .await?;
        field(answer, "notifications")
    }

    /// Marks every notification that carries the application's `key` seen, for
    /// every person. Needs the scope `notifications:write`. Answers how many.
    pub async fn acknowledge_notifications(&self, key: &str) -> Result<u64, Error> {
        let answer: Value = self
            .with_body(
                Method::POST,
                "/v1/notifications/acknowledge",
                &json!({ "key": key }),
            )
            .await?;
        field(answer, "acknowledged")
    }

    /// The signed-in person's notifications, newest first, before the notification
    /// `before`, at most `limit` (50 unless given, 200 at most), with how
    /// many are unseen.
    pub async fn notifications(
        &self,
        before: Option<i64>,
        limit: Option<u32>,
    ) -> Result<NotificationList, Error> {
        let mut query: Vec<(&str, i64)> = Vec::new();
        if let Some(b) = before {
            query.push(("before", b));
        }
        if let Some(l) = limit {
            query.push(("limit", i64::from(l)));
        }
        self.send(self.request(Method::GET, "/v1/notifications").query(&query))
            .await
    }

    /// The signed-in person's time zone, quiet hours and digest time.
    pub async fn notification_settings(&self) -> Result<NotificationSettings, Error> {
        self.get("/v1/notifications/settings").await
    }

    pub async fn set_notification_settings(
        &self,
        s: &NotificationSettings,
    ) -> Result<NotificationSettings, Error> {
        self.with_body(Method::PUT, "/v1/notifications/settings", s)
            .await
    }

    /// Marks one of the signed-in person's notifications seen. Answers whether it
    /// was new to them.
    pub async fn mark_notification_seen(&self, id: i64) -> Result<bool, Error> {
        let answer: Value = self
            .send(self.request(Method::POST, &format!("/v1/notifications/{id}/seen")))
            .await?;
        field(answer, "was_new")
    }
}

/// The response, or the server's refusal as an [`Error::Api`].
async fn refused(response: reqwest::Response) -> Result<reqwest::Response, Error> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let request_id = request_id_of(&response);
    let body: Value = response.json().await.unwrap_or(Value::Null);
    Err(api_error(status, request_id, &body))
}

/// The id the server gave the request, to quote when asking about it.
fn request_id_of(response: &reqwest::Response) -> Option<String> {
    response
        .headers()
        .get("X-Request-Id")
        .and_then(|v| v.to_str().ok())
        .map(String::from)
}

/// The server's refusal, read from its JSON error body: the code and the
/// message it gave, or `unknown` and the status when it gave none.
fn api_error(status: reqwest::StatusCode, request_id: Option<String>, body: &Value) -> Error {
    Error::Api {
        status: status.as_u16(),
        code: body["error"]["code"]
            .as_str()
            .unwrap_or("unknown")
            .to_string(),
        message: body["error"]["message"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| format!("the server answered {status}")),
        request_id,
    }
}

/// An enum's word, as the wire has it, for a query.
fn word(value: &impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default()
}

/// One field of an answer, read as `T`.
fn field<T: DeserializeOwned>(mut answer: Value, name: &str) -> Result<T, Error> {
    serde_json::from_value(answer[name].take())
        .map_err(|e| Error::Transport(format!("{name}: an answer not as described: {e}")))
}
