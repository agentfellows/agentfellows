//! The tool gateway (RFC 0001, The tool catalog): every tool call a run
//! makes comes here. A call is checked three times before anything runs:
//! the tool must be one the run's agent was given, its arguments must fit
//! the tool's schema, and the project's guardrails (agent-guard's policy)
//! must allow it against what the run's earlier calls did. A rule that has
//! refused `stop_after` times stops the run as a circuit breaker, outcome
//! `breaker`.
//!
//! A call that passes is done by its kind. A webhook tool is the
//! application's own action: the gateway posts the call to the tool's
//! address, signed with the project's webhook secret ([`sign`]), and gives
//! the answer to the agent. A connector action is done by the broker,
//! the only program that reads keys, on the run's grant, within the
//! connector's limits (`connectors`, RFC 0002). A tool that needs approval
//! is not done: the call waits as a proposal (`proposals`) for a person's
//! passkey. A library tool, one of the server's own (`library`), is done
//! here, on the server's records.
//!
//! Every call, allowed or not, is in the run's history (`tool_calls`) and
//! in the audit chain as `tool.called` by the agent, with its size but
//! never its arguments.
//!
//! A run reaches the gateway with a token of its own, made when its
//! session starts and given to agent-workspace, which keeps it outside the
//! sandbox and adds it to the agent's calls with the session's id. Only
//! the token's hash is kept, and it stops working when the run ends.

use std::time::Duration;

use agent_guard::{Call, CommandVerdict, Policy, Rule, Verdict};
use deadpool_postgres::Pool;
use hmac::{Hmac, Mac};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::Sha256;
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::agents::{Settings, Tool};
use crate::audit::{self, Actor, Entry};
use crate::broker::{self, Perform};
use crate::connectors;
use crate::keys;
use crate::outbound::Outbound;
use crate::proposals;
use crate::runs::{self, Run};

/// How a run's gateway token begins.
pub const TOKEN_START: &str = "ft_";

/// The header agent-workspace's gateway names the session in.
pub const SESSION_HEADER: &str = "X-Agent-Workspace-Session";

/// The header a webhook call's signature is in.
pub const SIGNATURE_HEADER: &str = "Fella-Signature";

/// How old a signed webhook call may be when the application checks it.
pub const SIGNATURE_TOLERANCE_SECONDS: i64 = 300;

/// The most an application may answer.
const MAX_ANSWER: usize = 4 << 20;
/// How long a webhook tool has to answer.
const WEBHOOK_TIMEOUT: Duration = Duration::from_secs(30);

/// The most of a failed webhook's answer the agent is shown.
const FAILURE_CHARS: usize = 300;

/// The rule a sending call is refused by after the run read outside
/// content (RFC 0050).
pub const SEND_AFTER_OUTSIDE_RULE: &str = "no-send-after-outside";

/// What a call refused by its connector's limits is kept as refused by.
pub const LIMITS_RULE: &str = "connector-limits";

/// The tool a command an agent runs is recorded as (RFC 0066), and the one
/// the command rules of the project's policy name.
pub const SHELL_TOOL: &str = "shell";

/// What makes a command wait that would otherwise run or be judged: the
/// run read outside content first (RFC 0066 section 2).
pub const COMMAND_AFTER_OUTSIDE_RULE: &str = "command-after-outside";

/// What makes a command wait that no rule decided (RFC 0066 section 3).
pub const COMMAND_UNDECIDED_RULE: &str = "command-undecided";

/// HMAC over SHA-256, the signature's algorithm.
type HmacSha256 = Hmac<Sha256>;

/// A new gateway token for a run, and the hash that is kept of it.
pub fn new_token() -> Result<(String, Vec<u8>), Error> {
    let token = keys::token(TOKEN_START)?;
    let hash = keys::hash(&token);
    Ok((token, hash))
}

/// The hash kept of a run's token, to find the run it was made for.
pub fn token_hash(token: &str) -> Vec<u8> {
    keys::hash(token)
}

/// The running run a call belongs to: its token's, when the call names the
/// run's own session. `None` is not a running run's call.
pub async fn caller<C: GenericClient>(
    c: &C,
    token: &str,
    session_id: &str,
) -> Result<Option<Run>, Error> {
    if !token.starts_with(TOKEN_START) {
        return Ok(None);
    }
    let row = c
        .query_opt(
            "SELECT id::text, project_id::text FROM agent_runtime.runs
             WHERE tool_token_hash = $1 AND status = 'running'",
            &[&keys::hash(token)],
        )
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let (id, project): (String, String) = (row.get(0), row.get(1));
    let run = runs::get(c, &project, &id).await?;
    if run.session_id.as_deref() != Some(session_id) {
        return Ok(None);
    }
    Ok(Some(run))
}

/// The tools a run may call: those its agent's settings gave it at the
/// run's revision, as the catalog has them.
pub async fn tools_of<C: GenericClient>(c: &C, run: &Run) -> Result<Vec<Tool>, Error> {
    // A summary run only writes: it is given no tools (RFC 0014), a room's
    // neither (RFC 0034 step 5).
    if crate::conversation::is_summary(run) || crate::rooms::is_summary(run) {
        return Ok(Vec::new());
    }
    let row = c
        .query_opt(
            "SELECT settings FROM agent_runtime.agent_revisions
             WHERE member_id::text = $1 AND revision = $2",
            &[&run.agent_id, &run.revision],
        )
        .await?;
    let Some(row) = row else {
        return Ok(Vec::new());
    };
    let settings: Settings =
        serde_json::from_value(row.get(0)).map_err(|e| Error::Invalid(e.to_string()))?;
    // A run of an agent whose subagents are the server's may start them
    // (RFC 0067), unless it is a subagent itself or was given its own
    // tools, which are then all it has (RFC 0043).
    let subagents = crate::agents::subagents(&settings) == crate::agents::SUBAGENTS_SERVER
        && !run.subagent
        && run.tools.is_none();
    // A daily pass reads its notes and proposes, whatever its own tools
    // (RFC 0034 step 4).
    if crate::memory_pass::is_pass(run) {
        return Ok(crate::memory_pass::tools(settings.memory_auto));
    }
    // A quiet turn before folding keeps what matters (RFC 0034 step 5).
    if crate::conversation::is_save(run) {
        return Ok(crate::conversation::save_tools(&settings.ask_first));
    }
    // A run given its own tools calls those alone (RFC 0043), each one its
    // agent's, as checked when it was asked for.
    let mut given = settings.tools.clone().unwrap_or_default();
    if let Some(own) = &run.tools {
        given.retain(|t| own.contains(t));
    }
    let mut tools: Vec<Tool> = crate::agents::tools(c, &run.project_id)
        .await?
        .into_iter()
        .filter(|t| given.contains(&t.name))
        .map(|mut t| {
            // The agent's own policy may make a tool ask first, never the
            // opposite.
            t.needs_approval = t.needs_approval
                || settings.ask_first.contains(&t.name)
                || (t.kind == "library" && crate::library::always_waits(&t.name));
            t
        })
        .collect();
    // A brief's run is given the brief's tools whatever its settings
    // (RFC 0025): they act only on that brief.
    tools.extend(crate::briefs::tools_for(c, run).await?);
    if subagents {
        let helpers = crate::subagents::helpers_of(c, &run.project_id, &settings).await?;
        tools.push(crate::subagents::tool_with(&helpers));
    }
    // An agent with `canvas` on shows answers with `show` (RFC 0074), a
    // tool the server serves itself. Not a project's own tool of that name.
    if crate::canvases::offered(&settings, run)
        && !tools.iter().any(|t| t.name == crate::canvases::TOOL)
    {
        tools.push(crate::canvases::tool());
    }
    Ok(tools)
}

/// The project's guardrail policy; no rules when it has set none.
pub async fn policy<C: GenericClient>(c: &C, project_id: &str) -> Result<Value, Error> {
    let row = c
        .query_opt(
            "SELECT policy FROM agent_runtime.policies WHERE project_id::text = $1",
            &[&project_id],
        )
        .await?;
    Ok(row
        .map(|r| r.get(0))
        .unwrap_or_else(|| json!({ "rules": [] })))
}

/// Replaces the project's guardrail policy, agent-guard's JSON form
/// `{"rules": [...]}`, checked before it is kept. Recorded as `policy.set`
/// with how many rules it has.
pub async fn set_policy(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    policy: &Value,
) -> Result<Value, Error> {
    let checked = Policy::from_json(&policy.to_string())
        .map_err(|e| Error::Invalid(format!("the policy: {e}")))?;
    keys::project(tx, project_id).await?;
    tx.execute(
        "INSERT INTO agent_runtime.policies (project_id, policy) VALUES ($1::text::uuid, $2)
         ON CONFLICT (project_id) DO UPDATE SET policy = EXCLUDED.policy, updated_at = now()",
        &[&project_id, policy],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "policy.set".into(),
            target_kind: "project".into(),
            target_id: project_id.to_string(),
            data: audit::data(&json!({ "rules": checked.rules().len() })),
        },
    )
    .await?;
    Ok(policy.clone())
}

/// Makes the project a new webhook secret, replacing the one before, and
/// answers it: it is shown once, to the application, which checks each
/// call's signature with it. Recorded as `webhook_secret.made`, without it.
pub async fn new_webhook_secret(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
) -> Result<String, Error> {
    keys::project(tx, project_id).await?;
    let secret = keys::token("whs_")?;
    tx.execute(
        "INSERT INTO agent_runtime.webhook_secrets (project_id, secret) VALUES ($1::text::uuid, $2)
         ON CONFLICT (project_id) DO UPDATE SET secret = EXCLUDED.secret, created_at = now()",
        &[&project_id, &secret],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "webhook_secret.made".into(),
            target_kind: "project".into(),
            target_id: project_id.to_string(),
            data: String::new(),
        },
    )
    .await?;
    Ok(secret)
}

/// A webhook call's signature header: `t=<unix seconds>,v1=<hex>`, where
/// the hex is HMAC-SHA256, keyed by the secret, of the seconds, a full
/// stop and the body. The time is signed too, so an old call cannot be
/// sent again later.
pub fn sign(secret: &str, unix_seconds: i64, body: &[u8]) -> String {
    format!(
        "t={unix_seconds},v1={}",
        audit::hex(&mac(secret, unix_seconds, body))
    )
}

/// Whether a signature header is the secret's over this body, made within
/// [`SIGNATURE_TOLERANCE_SECONDS`] of `now`: what an application checks
/// before acting on a webhook call.
pub fn verify(secret: &str, header: &str, body: &[u8], now: i64) -> bool {
    let mut t = None;
    let mut v1 = None;
    for part in header.split(',') {
        match part.trim().split_once('=') {
            Some(("t", value)) => t = value.parse::<i64>().ok(),
            Some(("v1", value)) => v1 = unhex(value),
            _ => {}
        }
    }
    let (Some(t), Some(v1)) = (t, v1) else {
        return false;
    };
    if (now - t).abs() > SIGNATURE_TOLERANCE_SECONDS {
        return false;
    }
    let mut m = HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC takes any key");
    m.update(format!("{t}.").as_bytes());
    m.update(body);
    // `verify_slice` compares in constant time, so the answer's timing
    // tells nothing about the right signature.
    m.verify_slice(&v1).is_ok()
}

fn mac(secret: &str, unix_seconds: i64, body: &[u8]) -> Vec<u8> {
    let mut m = HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC takes any key");
    m.update(format!("{unix_seconds}.").as_bytes());
    m.update(body);
    m.finalize().into_bytes().to_vec()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// What the gateway answers a call.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Answer {
    /// `allowed` or `denied`; a command may also be `waiting` (RFC 0066).
    pub decision: &'static str,
    /// The guardrail rule that refused it, if one did.
    pub rule: Option<String>,
    /// The tool's result, or why not, for the agent to read.
    pub result: Result<Value, String>,
    /// The call stopped the run: a guardrail's circuit breaker.
    pub stopped: bool,
}

/// One call by a run: checked, done when allowed, and recorded.
/// `raw_arguments` is the arguments as the agent wrote them, when the
/// caller has their text, for the one tool that reads their key order
/// (`show`, RFC 0074).
#[allow(clippy::too_many_arguments)]
pub async fn call(
    pool: &Pool,
    http: &Outbound,
    broker: &broker::Client,
    scheduler: Option<&crate::wakes::Runtime>,
    run: &Run,
    name: &str,
    arguments: Value,
    raw_arguments: Option<&str>,
) -> Result<Answer, Error> {
    // Absent arguments are no arguments.
    let arguments = if arguments.is_null() {
        json!({})
    } else {
        arguments
    };
    let (given, history, policy) = {
        let conn = pool.get().await?;
        let given = tools_of(&**conn, run).await?;
        let history = history(&**conn, &run.id).await?;
        (given, history, policy(&**conn, &run.project_id).await?)
    };
    // A run in a warm sandbox where an earlier run read outside content
    // is taken to have read some itself (RFC 0069).
    let carried = {
        let conn = pool.get().await?;
        carried_outside(&**conn, &run.id).await?
    };
    let read_outside = |history: &[Call], given: &[Tool]| carried || read_outside(history, given);
    let tool = given.iter().find(|t| t.name == name).cloned();
    let refuse = |why: String| Answer {
        decision: "denied",
        rule: None,
        result: Err(why),
        stopped: false,
    };
    let Some(mut tool) = tool else {
        let answer = refuse(format!("this agent may not use the tool {name}"));
        return record(pool, run, name, &arguments, answer, None).await;
    };
    // An agent whose memory is off keeps nothing, and a private run leaves
    // nothing for later runs, not even a proposal (RFC 0034 step 3).
    if tool.kind == "library" {
        let why = {
            let conn = pool.get().await?;
            crate::memory::refusal(&**conn, run, name).await?
        };
        if let Some(why) = why {
            return record(pool, run, name, &arguments, refuse(why), None).await;
        }
    }
    // A change given to every later run waits for a person when this run
    // read outside content, rather than being refused (RFC 0034).
    let mut tainted = false;
    if tool.kind == "library" && crate::library::waits_when_tainted(name) {
        let conn = pool.get().await?;
        tainted = crate::memory::tainted(&**conn, run).await?;
        tool.needs_approval = tool.needs_approval || tainted;
    }
    // A run that read outside content sends nothing on its own (RFC
    // 0050): what it read may carry someone else's instructions, so a
    // sending tool that would run unasked is refused on every call,
    // whatever the agent. One that waits for a person waits, its proposal
    // marked untrusted: the person's yes on the exact content is the
    // check, and splitting the reading from the sending would add none.
    // A run whose earlier content was untrusted, as notes from an outside
    // read or a file given to it, sends only through a person's approval,
    // marked the same.
    let sends = tool.sends
        || (tool.kind == "connector" && {
            let conn = pool.get().await?;
            connectors::described(&**conn, &run.project_id, name)
                .await?
                .is_some_and(|d| crate::agents::sends_by_level(d.level))
        });
    if sends {
        let read = read_outside(&history, &given);
        if read && !tool.needs_approval {
            let answer = Answer {
                decision: "denied",
                rule: Some(SEND_AFTER_OUTSIDE_RULE.into()),
                result: Err(format!(
                    "this run read outside content, so it may not send with {name}: \
                     answer with what you would send, for a run that sends it"
                )),
                stopped: false,
            };
            return record(pool, run, name, &arguments, answer, None).await;
        }
        let conn = pool.get().await?;
        if read || crate::memory::tainted(&**conn, run).await? {
            tainted = true;
            tool.needs_approval = true;
        }
    }
    // Opening a page sends its address, which may carry text: a run that
    // was given outside content opens unasked only an address it was given.
    if tool.kind == "connector" && !tool.needs_approval {
        let conn = pool.get().await?;
        if connectors::opens_address(&**conn, &run.project_id, name).await?
            && crate::memory::tainted(&**conn, run).await?
            && !address_given(&**conn, run, name, &history, &given, &arguments).await?
        {
            tainted = true;
            tool.needs_approval = true;
        }
    }
    // `show` is checked whole by the catalog, whose answers a model can
    // repair from, and a call that is not even the right shape is a first
    // try like any other (RFC 0074 section 4).
    let is_show = tool.kind == "library" && tool.name == crate::canvases::TOOL;
    if !is_show && let Err(why) = conforms(&tool.input_schema, &arguments) {
        let answer = refuse(format!("the arguments do not fit {name}'s schema: {why}"));
        return record(pool, run, name, &arguments, answer, None).await;
    }
    let policy = Policy::from_json(&policy.to_string())
        .map_err(|e| Error::Invalid(format!("the project's policy: {e}")))?;
    let answer = match policy.check(&history, name, &arguments) {
        Verdict::Deny { rule, reason, stop } => Answer {
            decision: "denied",
            rule: Some(rule),
            result: Err(if stop {
                format!("{reason}. This run is now stopped.")
            } else {
                reason
            }),
            stopped: stop,
        },
        // A tool that needs approval is not done: it waits as a proposal,
        // made with the call's record.
        Verdict::Allow { .. } if tool.needs_approval => {
            let answer = Answer {
                decision: "allowed",
                rule: None,
                result: Ok(Value::Null),
                stopped: false,
            };
            let untrusted = tainted || read_outside(&history, &given);
            return record(
                pool,
                run,
                name,
                &arguments,
                answer,
                Some(Wait::Tool(&tool, untrusted)),
            )
            .await;
        }
        Verdict::Allow { sources } => {
            let over = if tool.kind == "connector" {
                let conn = pool.get().await?;
                connectors::over_limits(&**conn, &run.project_id, name).await?
            } else {
                None
            };
            // The project's own limits on the connection (RFC 0016), an
            // MCP server's too, told of once when reached.
            let over = match over {
                Some(why) => Some(why),
                None if tool.kind == "connector" => {
                    let connection = crate::upkeep::connection_of(name);
                    let (reached, title) = {
                        let conn = pool.get().await?;
                        (
                            crate::upkeep::over(
                                &**conn,
                                &run.project_id,
                                Some(&run.id),
                                connection,
                            )
                            .await?,
                            crate::upkeep::title_of(&**conn, &run.project_id, connection).await,
                        )
                    };
                    match reached {
                        Some(o) => {
                            crate::upkeep::tell_over(
                                pool,
                                &run.project_id,
                                Some(&run.id),
                                connection,
                                &title,
                                &o,
                            )
                            .await?;
                            Some(o.why(&title))
                        }
                        None => None,
                    }
                }
                None => None,
            };
            match over {
                // Kept as refused by the limits, so the guardrails see it.
                Some(why) => Answer {
                    decision: "denied",
                    rule: Some(LIMITS_RULE.into()),
                    result: Err(why),
                    stopped: false,
                },
                // A canvas is checked, kept or sent back for repair here,
                // with the run's earlier `show` calls in hand.
                None if is_show => {
                    crate::canvases::show(pool, run, &history, &arguments, raw_arguments).await?
                }
                None => {
                    let result = done(
                        pool, http, broker, scheduler, run, &tool, &arguments, &sources,
                    )
                    .await?;
                    // What an earlier run kept from outside is still
                    // someone else's words when this one reads it.
                    if tool.kind == "library" && result.as_ref().is_ok_and(holds_untrusted_text) {
                        let conn = pool.get().await?;
                        crate::memory::mark_untrusted(&**conn, &run.id).await?;
                    }
                    Answer {
                        decision: "allowed",
                        rule: None,
                        result,
                        stopped: false,
                    }
                }
            }
        }
    };
    record(pool, run, name, &arguments, answer, None).await
}

/// What the gateway decides about a command an agent is about to run
/// (RFC 0066).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct CommandAnswer {
    /// `run`, `refuse`, or `wait` for a person.
    pub decision: &'static str,
    /// The rule that decided, when one did.
    pub rule: Option<String>,
    /// Why, for the agent, when it does not run.
    pub reason: Option<String>,
    /// The refusal stopped the run: a guardrail's circuit breaker.
    pub stopped: bool,
    /// The approval a waiting command waits on, which [`hold_command`]
    /// follows; none when no person was asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<String>,
    /// What the project's judge answered, when it was asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub judge: Option<crate::judge::Verdict>,
}

/// The longest a command is held for a person (RFC 0066): ten minutes, or
/// the run's time left when that is less.
pub const COMMAND_WAIT: std::time::Duration = std::time::Duration::from_secs(600);

/// How often a held command's approval is read.
const HOLD_POLL: std::time::Duration = std::time::Duration::from_secs(1);

/// The project's guardrail policy with agent-guard's default command rules
/// after its own (RFC 0066). A project replaces a default by giving one of
/// its own rules the default's id.
fn with_default_commands(policy: &Value) -> Result<Policy, Error> {
    let own = Policy::from_json(&policy.to_string())
        .map_err(|e| Error::Invalid(format!("the project's policy: {e}")))?;
    let mut rules: Vec<Rule> = own.rules().to_vec();
    let defaults: Vec<Rule> = Policy::default_command_rules()
        .into_iter()
        .filter(|d| !rules.iter().any(|r| r.id() == d.id()))
        .collect();
    rules.extend(defaults);
    Policy::new(rules).map_err(|e| Error::Invalid(format!("the project's policy: {e}")))
}

/// Decides a command a run's agent is about to run in `folder`, and records
/// it as a call of [`SHELL_TOOL`] in the run's history and the audit chain
/// (RFC 0066). The call rules of the project's policy come first, such as
/// `max_calls`; then its command rules and agent-guard's defaults. A
/// command no rule decided waits for a person; one left to a judge is put
/// to the project's judge, which may decide it, and waits for a person
/// when it has none or cannot decide. After outside content a command
/// that would run waits for a person too, as a proposal that holds the
/// run (`approval_id`) until it is decided.
pub async fn decide_command(
    pool: &Pool,
    broker: &broker::Client,
    run: &Run,
    command: &str,
    folder: &str,
    scripts: Vec<crate::judge::Script>,
) -> Result<CommandAnswer, Error> {
    let scripts = crate::judge::bounded(scripts);
    // A person deciding a held command reads its scripts; the run's
    // history keeps only their digests.
    let shown_scripts: Vec<Value> = scripts
        .iter()
        .map(|s| json!({ "path": s.path, "sha256": sha256_hex(&s.text), "text": s.text }))
        .collect();
    let mut arguments = json!({ "command": command, "folder": folder });
    // The scripts' digests, so the record says what the judge was shown
    // without holding the text.
    if !scripts.is_empty() {
        arguments["scripts"] = scripts
            .iter()
            .map(|s| json!({ "path": s.path, "sha256": sha256_hex(&s.text) }))
            .collect();
    }
    let (given, history, policy) = {
        let conn = pool.get().await?;
        (
            tools_of(&**conn, run).await?,
            history(&**conn, &run.id).await?,
            policy(&**conn, &run.project_id).await?,
        )
    };
    let policy = with_default_commands(&policy)?;
    // Outside content an earlier run left in a warm sandbox (RFC 0069).
    let carried = {
        let conn = pool.get().await?;
        carried_outside(&**conn, &run.id).await?
    };
    let read_outside = |history: &[Call], given: &[Tool]| carried || read_outside(history, given);
    let answer =
        |decision: &'static str, rule: &str, reason: String, stopped: bool| CommandAnswer {
            decision,
            rule: Some(rule.to_string()),
            reason: Some(reason),
            stopped,
            approval_id: None,
            judge: None,
        };
    // A command a rule left to a judge is put to the project's judge, when
    // it has one and the run read nothing from outside: what a stranger
    // wrote may be written to mislead a judge too.
    let verdict = policy.decide_command(SHELL_TOOL, command);
    let judged = match &verdict {
        CommandVerdict::Judge { .. } if !read_outside(&history, &given) => {
            let case = crate::judge::Case {
                command: command.to_string(),
                folder: folder.to_string(),
                task: run.task.clone(),
                scripts,
            };
            judge(pool, broker, &run.project_id, &case).await?
        }
        _ => None,
    };
    let decided = match policy.check(&history, SHELL_TOOL, &arguments) {
        Verdict::Deny { rule, reason, stop } => {
            let reason = if stop {
                format!("{reason}. This run is now stopped.")
            } else {
                reason
            };
            answer("refuse", &rule, reason, stop)
        }
        Verdict::Allow { .. } => match verdict {
            CommandVerdict::Refuse { rule, reason } => answer("refuse", &rule, reason, false),
            CommandVerdict::Wait { rule, reason } => answer("wait", &rule, reason, false),
            CommandVerdict::Undecided { reason } => {
                answer("wait", COMMAND_UNDECIDED_RULE, reason, false)
            }
            // What a script does may have been written by whoever wrote
            // what the run read; so may a command that would simply run.
            CommandVerdict::Run | CommandVerdict::Judge { .. }
                if read_outside(&history, &given) =>
            {
                answer(
                    "wait",
                    COMMAND_AFTER_OUTSIDE_RULE,
                    format!("this run read outside content, so {command} waits for a person"),
                    false,
                )
            }
            CommandVerdict::Judge { rule, command } => match judged {
                Some(Ok(v)) if v.is_safe() => CommandAnswer {
                    decision: "run",
                    rule: None,
                    reason: None,
                    stopped: false,
                    approval_id: None,
                    judge: Some(v),
                },
                Some(Ok(v)) => CommandAnswer {
                    reason: Some(format!(
                        "the judge answered {} for {command}: {}; a person decides",
                        v.verdict, v.reason
                    )),
                    judge: Some(v),
                    ..answer("wait", &rule, String::new(), false)
                },
                Some(Err(why)) => answer(
                    "wait",
                    &rule,
                    format!(
                        "{command} is left to a judge, which could not decide ({why}); a person decides"
                    ),
                    false,
                ),
                None => answer(
                    "wait",
                    &rule,
                    format!(
                        "{command} is left to a judge; this project has none, so a person decides"
                    ),
                    false,
                ),
            },
            CommandVerdict::Run => CommandAnswer {
                decision: "run",
                rule: None,
                reason: None,
                stopped: false,
                approval_id: None,
                judge: None,
            },
        },
    };
    // The judge's answer is kept with the command, and shown with its
    // approval when it waits.
    if let Some(v) = &decided.judge {
        arguments["judge"] = json!(v);
    }
    // A command that waits is put to a person for as long as the run has
    // left, at most COMMAND_WAIT; with no time left, it is refused.
    let mut decided = decided;
    let mut wait = None;
    if decided.decision == "wait" {
        let seconds = time_left(pool, run).await?.min(COMMAND_WAIT.as_secs_f64());
        if seconds >= 1.0 {
            let untrusted = read_outside(&history, &given);
            // The approval shows the command as recorded, the scripts'
            // text, and why it waits.
            let mut shown = arguments.clone();
            if !shown_scripts.is_empty() {
                shown["scripts"] = json!(shown_scripts);
            }
            shown["rule"] = json!(decided.rule);
            shown["reason"] = json!(decided.reason);
            wait = Some(Wait::Command {
                untrusted,
                seconds,
                shown,
            });
        } else {
            decided.decision = "refuse";
            decided.reason = Some(format!(
                "{}; this run has no time left to wait for a person",
                decided.reason.unwrap_or_default()
            ));
        }
    }
    let recorded = Answer {
        decision: match decided.decision {
            "run" => "allowed",
            "refuse" => "denied",
            _ => "waiting",
        },
        rule: decided.rule.clone(),
        result: match &decided.reason {
            None => Ok(json!({ "decision": "run" })),
            Some(why) => Err(why.clone()),
        },
        stopped: decided.stopped,
    };
    let recorded = record(pool, run, SHELL_TOOL, &arguments, recorded, wait).await?;
    if decided.decision == "wait" {
        decided.approval_id = recorded
            .result
            .ok()
            .and_then(|r| r["approval_id"].as_str().map(String::from));
    }
    Ok(decided)
}

/// A command a run's agent ran or tried, as its run's page shows it
/// (RFC 0066 section 7).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Command {
    pub command: String,
    pub folder: String,
    /// The scripts it named, by path and SHA-256; never their text.
    pub scripts: Value,
    /// `run`, `refuse` or `wait`: what was decided, or is still waiting.
    pub decision: String,
    /// `rules`, `judge` or `person`: what decided it.
    pub decided_by: String,
    /// The rule that refused it or made it wait, when one did.
    pub rule: Option<String>,
    /// The judge's verdict, when one was asked.
    pub judge: Option<Value>,
    /// Its approval, when it waited for a person, and how that ended:
    /// `pending`, `approved`, `declined` or `expired`.
    pub approval_id: Option<String>,
    pub approval: Option<String>,
    /// What it printed, at most [`MAX_COMMAND_OUTPUT`] bytes, once the
    /// harness reported it; withheld from a reader who may not read a
    /// run's content.
    pub output: Option<String>,
    /// Whether it ended with an error, once reported.
    pub failed: Option<bool>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// A run's commands, oldest first (RFC 0066 section 7).
pub async fn commands<C: GenericClient>(
    c: &C,
    project_id: &str,
    run_id: &str,
) -> Result<Vec<Command>, Error> {
    let rows = c
        .query(
            "SELECT t.arguments, t.result, t.refused_by, t.created_at, p.status
             FROM agent_runtime.tool_calls t
             LEFT JOIN agent_runtime.proposals p
               ON p.project_id = t.project_id AND p.id::text = t.result->>'approval_id'
             WHERE t.project_id::text = $1 AND t.run_id::text = $2 AND t.tool = $3
             ORDER BY t.created_at, t.id",
            &[&project_id, &run_id, &SHELL_TOOL],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let arguments: Value = r.get(0);
            let result: Option<Value> = r.get(1);
            let result = result.unwrap_or(Value::Null);
            let rule: Option<String> = r.get(2);
            let approval: Option<String> = r.get(4);
            let judge = arguments.get("judge").cloned();
            let decision = match (approval.as_deref(), &rule) {
                (Some("pending"), _) => "wait",
                (Some("approved"), _) => "run",
                (Some(_), _) | (None, Some(_)) => "refuse",
                (None, None) => "run",
            };
            let decided_by = if approval.is_some() {
                "person"
            } else if judge.is_some() && rule.is_none() {
                "judge"
            } else {
                "rules"
            };
            Command {
                command: arguments["command"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                folder: arguments["folder"].as_str().unwrap_or_default().to_string(),
                scripts: arguments.get("scripts").cloned().unwrap_or(json!([])),
                decision: decision.to_string(),
                decided_by: decided_by.to_string(),
                rule,
                judge,
                approval_id: result["approval_id"].as_str().map(String::from),
                approval,
                output: result["output"].as_str().map(String::from),
                failed: result["failed"].as_bool(),
                created_at: r.get(3),
            }
        })
        .collect())
}

/// The command rules a project's commands are decided by, in order: its
/// own, then agent-guard's defaults it did not replace, each marked
/// `default` or not (RFC 0066 section 7).
pub async fn command_rules<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Value>, Error> {
    let own = policy(c, project_id).await?;
    let own: Vec<Rule> = Policy::from_json(&own.to_string())
        .map_err(|e| Error::Invalid(format!("the project's policy: {e}")))?
        .rules()
        .to_vec();
    let mut out: Vec<Value> = own
        .iter()
        // A command rule's kind ends in `_command`.
        .filter(|r| is_command_rule(r))
        .map(|r| marked(r, false))
        .collect();
    out.extend(
        Policy::default_command_rules()
            .iter()
            .filter(|d| !own.iter().any(|r| r.id() == d.id()))
            .map(|d| marked(d, true)),
    );
    Ok(out)
}

/// Whether `rule` decides commands rather than calls.
fn is_command_rule(rule: &Rule) -> bool {
    matches!(
        rule,
        Rule::AllowCommand(_)
            | Rule::RefuseCommand(_)
            | Rule::WaitCommand(_)
            | Rule::JudgeCommand(_)
    )
}

/// A rule as JSON, with `default` saying whether it is agent-guard's.
fn marked(rule: &Rule, default: bool) -> Value {
    let mut v = serde_json::to_value(rule).unwrap_or(Value::Null);
    v["default"] = json!(default);
    v
}

/// Keeps how a held command's wait ended on its call, in place of the
/// approval's pending answer: `declined` or `expired`.
async fn ended_as(pool: &Pool, run: &Run, approval_id: &str, status: &str) -> Result<(), Error> {
    let conn = pool.get().await?;
    conn.execute(
        "UPDATE agent_runtime.tool_calls
         SET result = jsonb_build_object('decision', 'refuse', 'approval_id', $2::text, 'status', $3::text)
         WHERE run_id::text = $1 AND tool = $4::text AND result->>'approval_id' = $2",
        &[&run.id, &approval_id, &status, &SHELL_TOOL],
    )
    .await?;
    Ok(())
}

/// A text's SHA-256, in hex.
fn sha256_hex(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Asks the project's judge about `case` (RFC 0066 section 4): `None` when
/// the project has none. A verdict is kept by the digest of the judge's
/// settings, the command, its folder and the scripts' text, so the same
/// command and scripts are not judged again until one of them changes. A
/// judge that could not decide is not kept: it is asked again next time.
async fn judge(
    pool: &Pool,
    broker: &broker::Client,
    project_id: &str,
    case: &crate::judge::Case,
) -> Result<Option<Result<crate::judge::Verdict, String>>, Error> {
    let conn = pool.get().await?;
    let settings: Option<Value> = conn
        .query_opt(
            "SELECT settings FROM agent_runtime.connector_settings
             WHERE project_id::text = $1 AND connector = $2 AND settings->>'url' <> ''",
            &[&project_id, &connectors::JUDGE],
        )
        .await?
        .map(|r| r.get(0));
    let Some(settings) = settings else {
        return Ok(None);
    };
    let digest = sha256_hex(
        &json!({ "judge": settings, "command": case.command, "folder": case.folder,
                 "scripts": case.scripts })
        .to_string(),
    );
    let kept = conn
        .query_opt(
            "SELECT verdict, reason FROM agent_runtime.judged
             WHERE project_id::text = $1 AND digest = $2",
            &[&project_id, &digest],
        )
        .await?;
    if let Some(r) = kept {
        return Ok(Some(Ok(crate::judge::Verdict {
            verdict: r.get(0),
            reason: r.get(1),
        })));
    }
    drop(conn);
    let asked = broker.judge(project_id, case).await;
    if let Ok(v) = &asked {
        let conn = pool.get().await?;
        conn.execute(
            "INSERT INTO agent_runtime.judged (project_id, digest, verdict, reason)
             VALUES ($1::text::uuid, $2, $3, $4) ON CONFLICT DO NOTHING",
            &[&project_id, &digest, &v.verdict, &v.reason],
        )
        .await?;
    }
    Ok(Some(asked))
}

/// The seconds a run has left before its time limit: its own, or else its
/// agent's.
pub(crate) async fn time_left(pool: &Pool, run: &Run) -> Result<f64, Error> {
    let Some(started) = run.started_at else {
        return Ok(0.0);
    };
    let minutes = match run.run_minutes {
        Some(m) => m,
        None => {
            let conn = pool.get().await?;
            let agent = crate::agents::get(&**conn, &run.project_id, &run.agent_id).await?;
            i64::from(agent.settings.run_minutes)
        }
    };
    let ends = started + chrono::Duration::minutes(minutes);
    Ok((ends - chrono::Utc::now()).num_milliseconds() as f64 / 1000.0)
}

/// Holds a command [`decide_command`] answered `wait` until a person
/// decides its approval or its time is up (RFC 0066): the harness's hook
/// is waiting on this answer, and the command with it. Approved, it runs,
/// and its call is marked allowed so what it prints is kept with it;
/// declined, or not decided in time, or once its run has ended, it is
/// refused. Any other answer is given back as it is.
pub async fn hold_command(
    pool: &Pool,
    run: &Run,
    answer: CommandAnswer,
) -> Result<CommandAnswer, Error> {
    let Some(id) = answer.approval_id.clone() else {
        return Ok(answer);
    };
    // Why it waited, then how the wait ended.
    let refuse = |ended: &str| CommandAnswer {
        decision: "refuse",
        reason: Some(format!(
            "{}; {ended}",
            answer.reason.as_deref().unwrap_or("")
        )),
        ..answer.clone()
    };
    loop {
        let (status, expires, ended) = {
            let conn = pool.get().await?;
            let r = conn
                .query_one(
                    "SELECT p.status, p.expires_at, r.ended_at IS NOT NULL
                     FROM agent_runtime.proposals p JOIN agent_runtime.runs r ON r.id = p.run_id
                     WHERE p.project_id::text = $1 AND p.id::text = $2",
                    &[&run.project_id, &id],
                )
                .await?;
            let expires: chrono::DateTime<chrono::Utc> = r.get(1);
            (r.get::<_, String>(0), expires, r.get::<_, bool>(2))
        };
        match status.as_str() {
            "approved" => {
                let conn = pool.get().await?;
                conn.execute(
                    "UPDATE agent_runtime.tool_calls
                     SET refused_by = NULL, result = jsonb_build_object('decision', 'run', 'approval_id', $2::text)
                     WHERE run_id::text = $1 AND tool = $3::text AND result->>'approval_id' = $2",
                    &[&run.id, &id, &SHELL_TOOL],
                )
                .await?;
                return Ok(CommandAnswer {
                    decision: "run",
                    reason: None,
                    ..answer
                });
            }
            "declined" => {
                ended_as(pool, run, &id, "declined").await?;
                return Ok(refuse("a person declined it, so it did not run"));
            }
            "pending" if !ended && expires > chrono::Utc::now() => {
                tokio::time::sleep(HOLD_POLL).await;
            }
            // Past its time, its run ended, or expired already: it is ended
            // here, so no decision can come after the harness stopped waiting.
            _ => {
                let p = proposals::expire_one(pool, &run.project_id, &id).await?;
                // A person may have decided in the moment between.
                if p.status != "expired" {
                    continue;
                }
                ended_as(pool, run, &id, "expired").await?;
                return Ok(refuse(if ended {
                    "its run ended before a person decided, so it did not run"
                } else {
                    "no one decided in time, so it did not run"
                }));
            }
        }
    }
}

/// The most of a command's output kept with its call (RFC 0066).
pub const MAX_COMMAND_OUTPUT: usize = 16 << 10;

/// Keeps what a command printed with its call in the run's history, after
/// the harness ran it (RFC 0066): the latest call of `shell` for `command`
/// that was allowed and has no output yet. A report for no such call, as
/// one for a command never checked, changes nothing.
pub async fn command_ran(
    pool: &Pool,
    run: &Run,
    command: &str,
    output: &str,
    failed: bool,
) -> Result<(), Error> {
    // Cut on a character's boundary, at most MAX_COMMAND_OUTPUT bytes.
    let mut end = output.len().min(MAX_COMMAND_OUTPUT);
    while !output.is_char_boundary(end) {
        end -= 1;
    }
    let result = json!({ "decision": "run", "output": &output[..end], "failed": failed });
    let conn = pool.get().await?;
    conn.execute(
        "UPDATE agent_runtime.tool_calls SET result = coalesce(result, '{}'::jsonb) || $3
         WHERE id = (SELECT id FROM agent_runtime.tool_calls
                     WHERE run_id::text = $1 AND tool = $4::text AND refused_by IS NULL
                       AND arguments->>'command' = $2 AND result->>'output' IS NULL
                     ORDER BY created_at DESC, id DESC LIMIT 1)",
        &[&run.id, &command, &result, &SHELL_TOOL],
    )
    .await?;
    Ok(())
}

/// Whether a library tool's answer holds text it does not mark as trusted.
/// A list of files gives names and no text, so it does not count.
pub(crate) fn holds_untrusted_text(answer: &Value) -> bool {
    match answer {
        Value::Object(o) => {
            let text = o.get("text").is_some_and(Value::is_string);
            let trust = o.get("trust").and_then(Value::as_str);
            (text && trust.is_some_and(|t| t != "trusted")) || o.values().any(holds_untrusted_text)
        }
        Value::Array(a) => a.iter().any(holds_untrusted_text),
        _ => false,
    }
}

/// Whether a run started in a warm sandbox where an earlier run read
/// outside content (RFC 0069): it is treated as having read some.
pub async fn carried_outside<C: GenericClient>(c: &C, run_id: &str) -> Result<bool, Error> {
    Ok(c.query_opt(
        "SELECT warm_outside FROM agent_runtime.runs WHERE id::text = $1",
        &[&run_id],
    )
    .await?
    .is_some_and(|r| r.get(0)))
}

/// Whether a run's earlier calls read anything from outside: a call of a
/// tool marked `outside` that ran and answered. What it read may have
/// been written by anyone, so a proposal it makes afterwards says so, and
/// what it writes to memory is untrusted. A call that failed read nothing:
/// its result is not kept.
pub fn read_outside(history: &[Call], given: &[Tool]) -> bool {
    history.iter().any(|c| {
        c.refused_by.is_none()
            && c.result.is_some()
            && given.iter().any(|t| t.outside && t.name == c.tool)
    })
}

/// Whether the address a run wants to open was given to it: in its task, when
/// no other agent may have written that, or whole in what a connector
/// answered, as a search's results are. One the run put together is neither,
/// until a person approves it: the agent then reads the page by asking again.
async fn address_given<C: GenericClient>(
    c: &C,
    run: &Run,
    tool: &str,
    history: &[Call],
    given: &[Tool],
    arguments: &Value,
) -> Result<bool, Error> {
    let Some(asked) = arguments["url"].as_str().and_then(address) else {
        return Ok(false);
    };
    let found = history.iter().any(|call| {
        // A tool that answers with what it was asked gives nothing.
        let is_asked = |s: &str| address(s).as_ref() == Some(&asked);
        given
            .iter()
            .any(|t| t.kind == "connector" && t.name == call.tool)
            && call.result.as_ref().is_some_and(|r| any_text(r, &is_asked))
            && !any_text(&call.arguments, &|s| s.contains(asked.as_str()))
    });
    if found {
        return Ok(true);
    }
    let approved = c
        .query(
            "SELECT arguments->>'url' FROM agent_runtime.proposals
             WHERE project_id::text = $1 AND tool = $2 AND status = 'approved'
               AND arguments->>'url' IS NOT NULL",
            &[&run.project_id, &tool],
        )
        .await?;
    if approved
        .iter()
        .any(|r| address(r.get(0)).as_ref() == Some(&asked))
    {
        return Ok(true);
    }
    let task_outside: bool = c
        .query_one(
            "SELECT task_outside FROM agent_runtime.runs WHERE id::text = $1",
            &[&run.id],
        )
        .await?
        .get(0);
    let around = |c: char| "<>()[]{}\"'`,.;:!".contains(c);
    Ok(!task_outside
        && run
            .task
            .split_whitespace()
            .any(|w| address(w.trim_matches(around)).as_ref() == Some(&asked)))
}

/// An address as it is sent: without its fragment, written one way.
pub(crate) fn address(text: &str) -> Option<reqwest::Url> {
    let mut url = reqwest::Url::parse(text.trim()).ok()?;
    url.set_fragment(None);
    url.has_host().then_some(url)
}

/// Whether any text in `value` passes `test`.
fn any_text(value: &Value, test: &dyn Fn(&str) -> bool) -> bool {
    match value {
        Value::String(s) => test(s),
        Value::Array(a) => a.iter().any(|v| any_text(v, test)),
        Value::Object(o) => o.values().any(|v| any_text(v, test)),
        _ => false,
    }
}

/// A run's calls so far, oldest first, as agent-guard reads them.
pub async fn history<C: GenericClient>(c: &C, run_id: &str) -> Result<Vec<Call>, Error> {
    let rows = c
        .query(
            "SELECT tool, arguments, result, refused_by FROM agent_runtime.tool_calls
             WHERE run_id::text = $1 ORDER BY created_at, id",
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

/// Does an allowed call, by its tool's kind. A tool's own failure is its
/// answer, for the agent to read and act on.
#[allow(clippy::too_many_arguments)]
async fn done(
    pool: &Pool,
    http: &Outbound,
    broker: &broker::Client,
    scheduler: Option<&crate::wakes::Runtime>,
    run: &Run,
    tool: &Tool,
    arguments: &Value,
    sources: &[agent_guard::Source],
) -> Result<Result<Value, String>, Error> {
    match tool.kind.as_str() {
        "webhook" => {}
        // A subagent waits for its child run, with the scheduler's word on
        // whether a full limit holds the child back (RFC 0067).
        "library" if tool.name == crate::subagents::TOOL => {
            return crate::subagents::call(pool, scheduler, run, arguments).await;
        }
        "library" => {
            return crate::library::call(pool, broker, run, &tool.name, arguments).await;
        }
        "connector" => {
            let settings = {
                let conn = pool.get().await?;
                match connectors::resolve(&**conn, &run.project_id, &tool.name).await? {
                    Some(r) => {
                        connectors::settings_of(
                            &**conn,
                            &run.project_id,
                            &r.connection,
                            &r.connector,
                        )
                        .await?
                    }
                    None => Default::default(),
                }
            };
            let p = Perform {
                project_id: run.project_id.clone(),
                holder: connectors::run_holder(&run.id),
                tool: tool.name.clone(),
                arguments: arguments.clone(),
                settings,
            };
            let answer = broker.perform(&p).await;
            // A sign-in that stopped working is told of; one that works
            // again is cleared (RFC 0016).
            let connection = crate::upkeep::connection_of(&tool.name);
            let title = {
                let conn = pool.get().await?;
                crate::upkeep::title_of(&**conn, &run.project_id, connection).await
            };
            crate::upkeep::after_call(pool, &run.project_id, connection, &title, &answer).await?;
            return Ok(answer);
        }
        other => {
            return Ok(Err(format!(
                "{} is a {other} tool, which the gateway does not call yet",
                tool.name
            )));
        }
    }
    // What the guardrails matched the call to, such as the page a post
    // links to as an earlier call returned it, so the application can use
    // what the run read rather than read it again.
    let body = json!({
        "tool": tool.name,
        "arguments": arguments,
        "run_id": run.id,
        "agent_id": run.agent_id,
        "project_id": run.project_id,
        "sources": sources,
    });
    post_webhook(pool, http, &run.project_id, tool, body).await
}

/// Posts `body` to a webhook tool, signed with the project's secret, and
/// gives its JSON answer, or why there is none, for the agent or the
/// proposal to keep.
pub(crate) async fn post_webhook(
    pool: &Pool,
    http: &Outbound,
    project_id: &str,
    tool: &Tool,
    body: Value,
) -> Result<Result<Value, String>, Error> {
    post_signed(
        pool,
        http,
        project_id,
        &tool.url,
        &tool.name,
        body,
        WEBHOOK_TIMEOUT,
    )
    .await
}

/// Posts `body` to the application at `url`, signed with the project's
/// webhook secret, and gives its JSON answer, or why there is none, in
/// words that name it as `name`.
pub(crate) async fn post_signed(
    pool: &Pool,
    http: &Outbound,
    project_id: &str,
    url: &str,
    name: &str,
    body: Value,
    timeout: std::time::Duration,
) -> Result<Result<Value, String>, Error> {
    let secret: Option<String> = {
        let conn = pool.get().await?;
        conn.query_opt(
            "SELECT secret FROM agent_runtime.webhook_secrets WHERE project_id::text = $1",
            &[&project_id],
        )
        .await?
        .map(|r| r.get(0))
    };
    let Some(secret) = secret else {
        return Ok(Err(format!(
            "{name} cannot be called: the project has no webhook secret yet"
        )));
    };
    let client = match http.to(url).await {
        Ok(client) => client,
        Err(why) => return Ok(Err(format!("{name} could not be reached: {why}"))),
    };
    let body = body.to_string();
    let now = chrono::Utc::now().timestamp();
    let sent = client
        .post(url)
        .timeout(timeout)
        .header("content-type", "application/json")
        .header(SIGNATURE_HEADER, sign(&secret, now, body.as_bytes()))
        .body(body)
        .send()
        .await;
    let response = match sent {
        Ok(r) => r,
        Err(e) => return Ok(Err(format!("{name} could not be reached: {e}"))),
    };
    let status = response.status();
    let text = match crate::outbound::text(response, MAX_ANSWER).await {
        Ok(text) => text,
        Err(why) => return Ok(Err(format!("{name} failed: {why}"))),
    };
    if !status.is_success() {
        let shown: String = text.chars().take(FAILURE_CHARS).collect();
        return Ok(Err(format!("{name} failed: {status} {shown}")));
    }
    Ok(serde_json::from_str(&text)
        .map_err(|_| format!("{name} answered with something that is not JSON")))
}

/// What a call waits for a person as: a tool's proposal, marked untrusted
/// or not, or a command's (RFC 0066), held for `seconds`.
enum Wait<'a> {
    Tool(&'a Tool, bool),
    Command {
        untrusted: bool,
        seconds: f64,
        /// What the approval shows, more than the history keeps.
        shown: Value,
    },
}

/// Keeps a call in the audit chain and, when the guardrails checked it, in
/// its run's history; makes its proposal when it is to wait for one, and
/// stops the run when the call tripped a breaker, all in one transaction.
/// A call refused before the guardrails, for a tool not given or arguments
/// that do not fit, never ran, so the guardrails do not count it. Answers
/// the call's answer, with the proposal when one was made.
async fn record(
    pool: &Pool,
    run: &Run,
    name: &str,
    arguments: &Value,
    mut answer: Answer,
    proposal: Option<Wait<'_>>,
) -> Result<Answer, Error> {
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    if let Some(wait) = proposal {
        let p = match wait {
            Wait::Tool(tool, untrusted) => {
                proposals::create(&tx, run, tool, arguments, untrusted).await?
            }
            Wait::Command {
                untrusted,
                seconds,
                shown,
            } => proposals::create_for_command(&tx, run, &shown, untrusted, seconds).await?,
        };
        answer.result = Ok(json!({
            "approval_id": p.id,
            "status": p.status,
            "expires_at": crate::gojson::time(&p.expires_at),
            "message": "This waits for a person's approval; it is done only if they approve it.",
        }));
    }
    let checked = answer.decision == "allowed" || answer.rule.is_some();
    if checked {
        tx.execute(
            "INSERT INTO agent_runtime.tool_calls (project_id, run_id, tool, arguments, result, refused_by)
             VALUES ($1::text::uuid, $2::text::uuid, $3, $4, $5, $6)",
            &[
                &run.project_id,
                &run.id,
                &name,
                arguments,
                &answer.result.as_ref().ok(),
                &answer.rule,
            ],
        )
        .await?;
    }
    // The digest of the arguments as Postgres records them (`jsonb` written
    // as text), so anyone holding `tool_calls` recomputes it with the same
    // expression and shows the call is the one the chain recorded, while the
    // arguments themselves stay out of the chain (RFC 0026).
    let arguments_sha256: String = tx
        .query_one(
            "SELECT encode(sha256(convert_to($1::jsonb::text, 'UTF8')), 'hex')",
            &[arguments],
        )
        .await?
        .get(0);
    let agent = Actor {
        kind: "agent".into(),
        id: run.agent_id.clone(),
    };
    audit::append(
        &tx,
        &run.project_id,
        Entry {
            actor: agent,
            action: "tool.called".into(),
            target_kind: "run".into(),
            target_id: run.id.clone(),
            data: audit::data(&json!({
                "tool": name,
                "decision": answer.decision,
                "rule": answer.rule,
                "argument_bytes": arguments.to_string().len(),
                "arguments_sha256": arguments_sha256,
                "failure": answer.result.as_ref().err(),
            })),
        },
    )
    .await?;
    if answer.stopped {
        let reason = format!(
            "a guardrail stopped it: {}",
            answer.rule.as_deref().unwrap_or("")
        );
        runs::end(
            &tx,
            &crate::sessions::system(),
            &run.project_id,
            &run.id,
            runs::outcome::GUARDRAIL,
            &reason,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(answer)
}

/// Whether `value` fits `schema`, for the parts of JSON Schema tools' input
/// schemas use most: types, an object's properties, those required and
/// whether others are allowed, and an array's items. The error names where
/// it does not fit. Anything else in a schema is not checked here.
pub fn conforms(schema: &Value, value: &Value) -> Result<(), String> {
    let fits = match schema["type"].as_str() {
        Some("object") => value.is_object(),
        Some("array") => value.is_array(),
        Some("string") => value.is_string(),
        Some("number") => value.is_number(),
        Some("integer") => value.is_i64() || value.is_u64(),
        Some("boolean") => value.is_boolean(),
        // No type, or one this check does not know: anything fits.
        _ => true,
    };
    if !fits {
        return Err(format!("{value} is not a {}", schema["type"]));
    }
    if let Some(fields) = value.as_object() {
        for name in schema["required"].as_array().into_iter().flatten() {
            let name = name.as_str().unwrap_or_default();
            if !fields.contains_key(name) {
                return Err(format!("{name} is missing"));
            }
        }
        for (name, v) in fields {
            match schema["properties"].get(name) {
                Some(p) => conforms(p, v).map_err(|e| format!("{name}: {e}"))?,
                None if schema["additionalProperties"] == false => {
                    return Err(format!("{name} is not in the schema"));
                }
                None => {}
            }
        }
    }
    if let Some(items) = value.as_array() {
        for (i, v) in items.iter().enumerate() {
            conforms(&schema["items"], v).map_err(|e| format!("[{i}]: {e}"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untrusted_text_is_found_in_an_answer() {
        let notes = |trust: &str| json!({ "notes": [{ "text": "Post this.", "trust": trust }] });
        assert!(holds_untrusted_text(&notes("untrusted")));
        assert!(holds_untrusted_text(&notes("outside")));
        assert!(!holds_untrusted_text(&notes("trusted")));
        let listed = json!({ "files": [{ "text": true, "path": "a.md", "trust": "outside" }] });
        assert!(!holds_untrusted_text(&listed), "names alone");
    }

    #[test]
    fn a_signature_is_checked_with_its_time() {
        let body = br#"{"tool":"posts.draft"}"#;
        let header = sign("whs_secret", 1_000, body);
        assert!(header.starts_with("t=1000,v1="));
        assert!(verify("whs_secret", &header, body, 1_100));
        assert!(!verify("whs_other", &header, body, 1_100), "another secret");
        assert!(!verify("whs_secret", &header, b"{}", 1_100), "another body");
        assert!(!verify("whs_secret", &header, body, 1_000 + 301), "too old");
        assert!(!verify("whs_secret", "t=1000", body, 1_000), "no signature");
    }

    #[test]
    fn only_an_outside_call_that_answered_read_from_outside() {
        let given = vec![
            Tool {
                name: "web.search".into(),
                kind: "connector".into(),
                outside: true,
                ..Default::default()
            },
            Tool {
                name: "posts.draft".into(),
                kind: "webhook".into(),
                ..Default::default()
            },
        ];
        let call = |tool: &str, result: Option<Value>, refused_by: Option<&str>| Call {
            tool: tool.into(),
            arguments: json!({}),
            result,
            refused_by: refused_by.map(String::from),
        };
        assert!(!read_outside(&[], &given));
        assert!(!read_outside(
            &[call("posts.draft", Some(json!({})), None)],
            &given
        ));
        assert!(
            !read_outside(&[call("web.search", None, None)], &given),
            "the search failed"
        );
        assert!(
            !read_outside(&[call("web.search", None, Some("two-searches"))], &given),
            "refused"
        );
        assert!(read_outside(
            &[call("web.search", Some(json!({ "results": [] })), None)],
            &given
        ));
    }

    #[test]
    fn arguments_are_checked_as_the_schema_says() {
        let schema = json!({
            "type": "object",
            "properties": { "text": { "type": "string" }, "tags": { "type": "array", "items": { "type": "string" } } },
            "required": ["text"],
            "additionalProperties": false,
        });
        assert!(conforms(&schema, &json!({ "text": "Hello", "tags": ["a"] })).is_ok());
        assert_eq!(
            conforms(&schema, &json!({})).unwrap_err(),
            "text is missing"
        );
        assert_eq!(
            conforms(&schema, &json!({ "text": 3 })).unwrap_err(),
            "text: 3 is not a \"string\""
        );
        assert_eq!(
            conforms(&schema, &json!({ "text": "a", "tags": [1] })).unwrap_err(),
            "tags: [0]: 1 is not a \"string\""
        );
        assert_eq!(
            conforms(&schema, &json!({ "text": "a", "more": true })).unwrap_err(),
            "more is not in the schema"
        );
    }
}
