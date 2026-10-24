//! Rust client for `fella-server`'s `/v1` API: an agent system's runtime
//! behind one HTTP API. Every method is one request; each record is in
//! [`records`]. **Not ready for use:** the API will change before v0.1.0.
//!
//! ```no_run
//! # async fn example() -> Result<(), agentfellows_client::Error> {
//! use agentfellows_client::{Client, NewRun};
//!
//! let fella = Client::new("http://127.0.0.1:7080", "af_...");
//! let project = fella.project().await?;
//! let run = fella
//!     .request_run(&NewRun::new("0196...", "Write a post about Rust."), None)
//!     .await?;
//! println!("{}: run {} is {}", project.name, run.id, run.status);
//! # Ok(())
//! # }
//! ```
//!
//! An application's own webhook tools check each call with
//! [`webhook::verify`] before acting on it.

use std::fmt;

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
    "listKeys",
    "createKey",
    "revokeKey",
    "listAudit",
    "verifyAudit",
    "listPeople",
    "invitePerson",
    "startRegistration",
    "finishRegistration",
    "startSignIn",
    "finishSignIn",
    "signOut",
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
    "listTools",
    "addTool",
    "listProfiles",
    "createProfile",
    "listTiers",
    "setTier",
    "getAgent",
    "reviseAgent",
    "listRevisions",
    "restoreAgent",
    "listRuns",
    "requestRun",
    "getRun",
    "stopRun",
    "listHolds",
    "setHold",
    "clearHold",
    "listBudgets",
    "setBudget",
    "removeBudget",
    "getPolicy",
    "setPolicy",
    "newWebhookSecret",
    "listProposals",
    "getProposal",
    "startDecision",
    "finishDecision",
    "listConnectors",
    "putConnectorSecret",
    "removeConnectorSecret",
    "checkConnectorSecret",
];

/// Operations an application does not call, and why.
pub const NOT_HERE: &[(&str, &str)] = &[(
    "toolsMcp",
    "agents call their tools there, through agent-workspace, with their run's token",
)];

/// A client for one server and one key: an application's API key,
/// `af_...`, or a person's session, `fs_...`. Cloning is cheap: clones
/// share their connections.
#[derive(Clone, Debug)]
pub struct Client {
    base: String,
    key: String,
    http: reqwest::Client,
}

/// What can go wrong: the server refused or failed the request, or it
/// could not be reached or understood.
#[derive(Debug)]
pub enum Error {
    /// The server's answer. `code` is one of `invalid`, `unauthenticated`,
    /// `forbidden`, `not_found`, `conflict`, `internal` or `broker`.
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
}

impl NewRun {
    pub fn new(agent_id: &str, task: &str) -> NewRun {
        NewRun {
            agent_id: agent_id.to_string(),
            task: task.to_string(),
            labels: Vec::new(),
        }
    }

    pub fn label(mut self, label: &str) -> NewRun {
        self.labels.push(label.to_string());
        self
    }
}

/// Which runs to list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunsQuery {
    pub agent_id: Option<String>,
    pub label: Option<String>,
    /// 1 to 200; 50 when not given.
    pub limit: Option<i64>,
}

impl Client {
    /// A client for the server at `base`, such as `http://127.0.0.1:7080`,
    /// sending `key` as `Authorization: Bearer` with every request.
    pub fn new(base: &str, key: &str) -> Client {
        Client {
            base: base.trim_end_matches('/').to_string(),
            key: key.to_string(),
            http: reqwest::Client::new(),
        }
    }

    /// The same server with another key, such as a person's session.
    pub fn with_key(&self, key: &str) -> Client {
        Client {
            base: self.base.clone(),
            key: key.to_string(),
            http: self.http.clone(),
        }
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(&self.key)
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
    /// passkey.
    pub async fn invite_person(&self, name: &str) -> Result<Invited, Error> {
        self.with_body(Method::POST, "/v1/people", &json!({ "name": name }))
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

    /// Ends the session this client sends.
    pub async fn sign_out(&self) -> Result<(), Error> {
        self.send_empty(self.request(Method::POST, "/v1/sign-out"))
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

    /// `active`, `paused` or `retired`; retiring is for good and stops the
    /// member's runs.
    pub async fn set_member_status(
        &self,
        id: &str,
        status: &str,
        reason: &str,
    ) -> Result<Member, Error> {
        let body = json!({ "status": status, "reason": reason });
        self.with_body(Method::PUT, &format!("/v1/members/{id}/status"), &body)
            .await
    }

    // Agents and what they are checked against.

    pub async fn tools(&self) -> Result<Vec<Tool>, Error> {
        field(self.get("/v1/tools").await?, "tools")
    }

    pub async fn add_tool(&self, tool: &Tool) -> Result<Tool, Error> {
        self.with_body(Method::POST, "/v1/tools", tool).await
    }

    pub async fn profiles(&self) -> Result<Vec<Profile>, Error> {
        field(self.get("/v1/profiles").await?, "profiles")
    }

    pub async fn create_profile(&self, profile: &Profile) -> Result<Profile, Error> {
        self.with_body(Method::POST, "/v1/profiles", profile).await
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

    // Runs, holds and budgets.

    pub async fn runs(&self, q: &RunsQuery) -> Result<Vec<Run>, Error> {
        let mut query: Vec<(&str, String)> = Vec::new();
        if let Some(a) = &q.agent_id {
            query.push(("agent_id", a.clone()));
        }
        if let Some(l) = &q.label {
            query.push(("label", l.clone()));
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
    /// first hold's sentence. Send the same `idempotency_key` when
    /// retrying, and the run is asked for once.
    pub async fn request_run(
        &self,
        run: &NewRun,
        idempotency_key: Option<&str>,
    ) -> Result<Run, Error> {
        let mut req = self.request(Method::POST, "/v1/runs").json(run);
        if let Some(k) = idempotency_key {
            req = req.header("Idempotency-Key", k);
        }
        self.send(req).await
    }

    pub async fn run(&self, id: &str) -> Result<Run, Error> {
        self.get(&format!("/v1/runs/{id}")).await
    }

    /// Stops one run, leaving its agent as it is.
    pub async fn stop_run(&self, id: &str) -> Result<Run, Error> {
        self.send(self.request(Method::POST, &format!("/v1/runs/{id}/stop")))
            .await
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

    /// Sets a budget, replacing the one for the same scope and period.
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

    pub async fn set_policy(&self, policy: &Value) -> Result<Value, Error> {
        self.with_body(Method::PUT, "/v1/policy", policy).await
    }

    /// A new webhook secret, `whs_...`, replacing the one before: shown
    /// only now. Check each webhook call with it ([`webhook::verify`]).
    pub async fn new_webhook_secret(&self) -> Result<String, Error> {
        let answer: Value = self
            .send(self.request(Method::POST, "/v1/webhook-secret"))
            .await?;
        field(answer, "secret")
    }

    // Proposals: what waits for a person.

    /// Newest first, of one status when given (`pending`, `approved`,
    /// `declined`, `expired`).
    pub async fn proposals(
        &self,
        status: Option<&str>,
        limit: Option<i64>,
    ) -> Result<Vec<Proposal>, Error> {
        let mut query: Vec<(&str, String)> = Vec::new();
        if let Some(s) = status {
            query.push(("status", s.to_string()));
        }
        if let Some(n) = limit {
            query.push(("limit", n.to_string()));
        }
        let answer: Value = self
            .send(self.request(Method::GET, "/v1/proposals").query(&query))
            .await?;
        field(answer, "proposals")
    }

    pub async fn proposal(&self, id: &str) -> Result<Proposal, Error> {
        self.get(&format!("/v1/proposals/{id}")).await
    }

    /// Starts the passkey assertion that decides proposal `id` (`approve`
    /// or `decline`): for `person_id` when relayed with an API key, or for
    /// the signed-in person when `None`.
    pub async fn start_decision(
        &self,
        id: &str,
        person_id: Option<&str>,
        decision: &str,
    ) -> Result<Ceremony, Error> {
        let mut body = json!({ "decision": decision });
        if let Some(p) = person_id {
            body["person_id"] = json!(p);
        }
        self.with_body(
            Method::POST,
            &format!("/v1/proposals/{id}/decide/start"),
            &body,
        )
        .await
    }

    /// Finishes deciding with the person's passkey answer. An approved
    /// proposal is then done; answers the proposal as it then is.
    pub async fn finish_decision(
        &self,
        id: &str,
        ceremony: &str,
        credential: &Value,
        decision: &str,
    ) -> Result<Proposal, Error> {
        let body = json!({ "ceremony": ceremony, "credential": credential, "decision": decision });
        self.with_body(
            Method::POST,
            &format!("/v1/proposals/{id}/decide/finish"),
            &body,
        )
        .await
    }

    // Connectors and their keys. A key is given, checked and removed only
    // with a person's session, never an API key.

    pub async fn connectors(&self) -> Result<Connectors, Error> {
        self.get("/v1/connectors").await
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
}

/// The response, or the server's refusal as an [`Error::Api`].
async fn refused(response: reqwest::Response) -> Result<reqwest::Response, Error> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let request_id = response
        .headers()
        .get("X-Request-Id")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let body: Value = response.json().await.unwrap_or(Value::Null);
    Err(Error::Api {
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
    })
}

/// One field of an answer, read as `T`.
fn field<T: DeserializeOwned>(mut answer: Value, name: &str) -> Result<T, Error> {
    serde_json::from_value(answer[name].take())
        .map_err(|e| Error::Transport(format!("{name}: an answer not as described: {e}")))
}
