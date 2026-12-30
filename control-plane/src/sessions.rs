//! A run's session in agent-workspace (RFC 0001, Runs): starting it with
//! the run's manifest, copying its events, and ending the run with the
//! session's outcome. Every metered model reply goes into the ledger once,
//! in the transaction that moves the run's place in the event record, so a
//! run followed again after a restart picks up where it stopped and counts
//! nothing twice.
//!
//! When the session starts, the run is given its agent's memory pack
//! (`memory`), between the agent's instructions and its task.
//!
//! Starting a session is safe to repeat: the run's id is the session's
//! idempotency key, so agent-workspace answers a second start with the
//! session the first one made.

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde_json::{Value, json};

use agent_workspace::{Client, CreateSessionRequest, CreateTurnRequest};

use crate::Error;
use crate::agents;
use crate::audit::Actor;
use crate::connectors;
use crate::conversation;
use crate::gateway;
use crate::ledger;
use crate::memory;
use crate::org;
use crate::profiles::{self, KeyLookup};
use crate::runs::{self, Run};

/// Who ends a run when its session does: the server itself.
pub fn system() -> Actor {
    Actor {
        kind: "system".into(),
        id: "fella-server".into(),
    }
}

/// What agent-workspace calls the tool gateway in a session; a harness
/// with its own MCP client names the tools `project_<tool>`.
pub const TOOL_SERVICE: &str = "project";

/// The tool gateway as one session sees it: the service's address, under
/// which agent-workspace calls `/mcp`, and the run's own token for it.
pub struct ToolService {
    pub url: String,
    pub token: String,
}

/// A run's inputs as its session fetches them (RFC 0022): the run's own
/// token for them, and each file's name in `/inputs`, address, size,
/// digest and type.
pub struct Inputs {
    pub token: String,
    pub files: Vec<Value>,
}

/// Where a session fetches a run's inputs: beside the tool gateway, on
/// the same server, `<server>/v1/runs/<id>/inputs/<n>`.
pub fn inputs_url(tools_url: &str, run_id: &str, n: usize) -> String {
    format!("{}/runs/{run_id}/inputs/{n}", server_base(tools_url))
}

/// A run's skills as its session fetches them (RFC 0040): the same token
/// as its inputs, and each file's path under `/skills`, address, size and
/// digest.
pub struct Skills {
    pub token: String,
    pub files: Vec<Value>,
}

/// Where a session fetches a run's skill files:
/// `<server>/v1/runs/<id>/skills/<n>`.
pub fn skills_url(tools_url: &str, run_id: &str, n: usize) -> String {
    format!("{}/runs/{run_id}/skills/{n}", server_base(tools_url))
}

/// The level of a run's built-in tools (RFC 0066), from its agent's
/// settings and the harness it runs on.
fn builtins<'a>(settings: &'a agents::Settings, run: &Run) -> &'a str {
    agents::builtins(settings, run.harness.as_deref().unwrap_or("pi"))
}

/// Whether a run's commands are decided by the gateway before they run
/// (RFC 0066): its built-in tools are `guarded`.
fn guarded(settings: &agents::Settings, run: &Run) -> bool {
    builtins(settings, run) == agents::GUARDED
}

/// The server's `/v1`, beside the tool gateway at `/v1/tools`.
fn server_base(tools_url: &str) -> &str {
    let base = tools_url.trim_end_matches('/');
    base.strip_suffix("/tools").unwrap_or(base)
}

/// The session's manifest, as JSON, which agent-workspace reads as YAML:
/// the run's harness, model, time limit and budget, no network but the
/// agent's hosts, the tool gateway when the agent has tools, and the
/// files it was given. The model is always reached through
/// agent-workspace's own gateway. With `warm`, the minutes its sandbox is
/// kept for its thread's next run (RFC 0069), the session waits idle after
/// the run, for at most [`crate::warm::LIFE_MINUTES`] from its first.
pub fn manifest(
    run: &Run,
    settings: &agents::Settings,
    tools: Option<&ToolService>,
    inputs: Option<&Inputs>,
    skills: Option<&Skills>,
    warm: Option<i32>,
) -> String {
    let mut agent = json!({
        "harnesses": [run.harness.clone().unwrap_or_else(|| "pi".into())],
        "permissions": { "mode": "full" },
    });
    if let Some(model) = &run.model {
        agent["model"] = json!(model);
    }
    if let Some(effort) = &settings.effort {
        agent["effort"] = json!(effort);
    }
    // agent-workspace's own level (its RFC 0029): `guarded` is its
    // `shell` with each command checked. Any level loads only the
    // session's MCP services and no settings of the harness's own (RFC
    // 0026 step 1). pi takes only `shell`, and a talk session has no
    // harness.
    let harness = run.harness.as_deref().unwrap_or("pi");
    if harness != TALK {
        let level = builtins(settings, run);
        agent["builtins"] = json!(if level == agents::GUARDED {
            agents::SHELL
        } else {
            level
        });
        // The harness's own subagent tool (RFC 0067 section 7): on only
        // when the agent chose it; the server's subagents are runs.
        agent["subagents"] = json!(match agents::subagents(settings) {
            agents::SUBAGENTS_HARNESS => "harness",
            _ => "off",
        });
    }
    if tools.is_some() && guarded(settings, run) {
        agent["commands"] = json!({ "check": TOOL_SERVICE });
    }
    let short = run.id.split('-').next().unwrap_or(&run.id);
    let mut m = json!({
        "version": 1,
        "name": format!("run-{short}"),
        // The run's own time limit when it was asked for with one (RFC
        // 0039), else its agent's.
        "duration": format!("{}m", run.run_minutes.unwrap_or(i64::from(settings.run_minutes))),
        // A workspace of the run's own, fresh and thrown away after it
        // (RFC 0035): an agent's runs on different lanes run at once, and
        // a folder shared between them would let one wait on, or undo,
        // another. What lasts is kept outside it: memory, outputs, files.
        "workspace": {},
        "agent": agent,
        "budget": { "cost_usd": run.budget_usd },
        "network": { "egress": "deny", "allow": settings.hosts },
    });
    if let Some(t) = tools {
        m["tools"] =
            json!({ "services": [{ "name": TOOL_SERVICE, "url": t.url, "token": t.token }] });
    }
    if let Some(i) = inputs {
        m["inputs"] = json!({ "token": i.token, "files": i.files });
    }
    if let Some(sk) = skills {
        m["skills"] = json!({ "token": sk.token, "files": sk.files });
    }
    if let Some(minutes) = warm {
        m["warm"] = json!({
            "quiet": format!("{minutes}m"),
            "life": format!("{}m", crate::warm::LIFE_MINUTES),
        });
    }
    m.to_string()
}

/// The prompt: the agent's instructions, the catalog's instructions when it
/// shows canvases, its notes, its memory pack when it has one, its task, and
/// how to call its tools when it has any. pi has
/// no MCP client of its own: it calls them with agent-workspace's
/// `aw-tool`, and its prompt lists them (RFC 0026 step 4), after the
/// instructions and notes and before memory, so the list is part of what
/// a model provider can cache from one run to the next.
pub fn prompt(
    settings: &agents::Settings,
    notes: &str,
    memory: &str,
    conversation: &str,
    task: &str,
    tools: &[agents::Tool],
) -> String {
    let mut p = settings.instructions.clone();
    // The catalog's instructions come straight after the agent's own
    // (RFC 0074 section 3): the same text for every run on the catalog, so
    // a model provider can cache it. A run not given `show`, a subagent or
    // one with its own tools, is not told how to use it.
    let shows = tools
        .iter()
        .any(|t| t.kind == "library" && t.name == crate::canvas::TOOL);
    if shows
        && let Some(text) = settings
            .canvas
            .as_deref()
            .and_then(crate::canvas::instructions)
    {
        p.push_str(&format!("\n\n{}", text.trim_end()));
    }
    if !notes.is_empty() {
        p.push_str(&format!("\n\n{}", notes.trim_end()));
    }
    let through_shell = SHELL_TOOLS.contains(&settings.harness.as_str());
    if !tools.is_empty() && through_shell {
        p.push_str(&shell_tools(tools));
    }
    if !memory.is_empty() {
        p.push_str(&format!("\n\n{}", memory.trim_end()));
    }
    if conversation.is_empty() {
        p.push_str(&format!("\n\nYour task:\n{task}"));
    } else {
        p.push_str(&format!(
            "\n\n{conversation}\n\nThe newest message, your task:\n{task}"
        ));
    }
    if !tools.is_empty() && !through_shell {
        p.push_str(&format!(
            "\n\nTools: the tools whose names start with `{TOOL_SERVICE}_` are the ones you may use."
        ));
    }
    p
}

/// The tools a harness without an MCP client may call, each with what it
/// does and the JSON Schema of its arguments, and how to call one with
/// `aw-tool`. Sorted by name, so the same tools make the same text and a
/// provider's cache holds.
fn shell_tools(tools: &[agents::Tool]) -> String {
    let mut sorted: Vec<&agents::Tool> = tools.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    // A small model takes `aw-tool` for a tool of its own unless told it
    // is a program, so the example names a real tool of the run's.
    let example = sorted.first().map(|t| t.name.as_str()).unwrap_or("<tool>");
    let mut out = format!(
        "\n\nTools: `aw-tool` is a program in your sandbox. Call one of the tools below by \
         running it with your bash tool, the tool's name and its arguments as one JSON object \
         in single quotes, such as: `aw-tool {TOOL_SERVICE} {example} '{{\"name\": \"value\"}}'`. \
         It prints the tool's answer. These are the tools you may use:"
    );
    for t in sorted {
        // A tool given no schema takes any object.
        let schema = if t.input_schema.is_null() {
            json!({ "type": "object" })
        } else {
            t.input_schema.clone()
        };
        let about = t.description.trim();
        out.push_str(&format!("\n\n- `{}`", t.name));
        if !about.is_empty() {
            out.push_str(&format!(": {about}"));
        }
        out.push_str(&format!("\n  Arguments: {schema}"));
    }
    out
}

/// Takes up to `limit` queued runs of any project for starting: each is
/// marked running, with no session yet, in one statement, and two servers
/// never take the same run. A run waits until agent-shift has admitted it
/// (RFC 0035): its lane free and its limits with room.
pub async fn claim(pool: &Pool, limit: i64) -> Result<Vec<Run>, Error> {
    let conn = pool.get().await?;
    let rows = conn
        .query(
            "UPDATE agent_runtime.runs SET status = 'running', started_at = now()
             WHERE id IN (SELECT id FROM agent_runtime.runs WHERE status = 'queued' AND admitted
                          ORDER BY created_at LIMIT $1 FOR UPDATE SKIP LOCKED)
             RETURNING id::text, project_id::text",
            &[&limit],
        )
        .await?;
    let mut out = Vec::new();
    for r in rows {
        let (id, project): (String, String) = (r.get(0), r.get(1));
        out.push(runs::get(&**conn, &project, &id).await?);
    }
    Ok(out)
}

/// Runs being run that have a session or are starting one: what a server
/// follows when it starts again.
pub async fn running(pool: &Pool) -> Result<Vec<Run>, Error> {
    let conn = pool.get().await?;
    let rows = conn
        .query(
            "SELECT id::text, project_id::text FROM agent_runtime.runs WHERE status = 'running'",
            &[],
        )
        .await?;
    let mut out = Vec::new();
    for r in rows {
        let (id, project): (String, String) = (r.get(0), r.get(1));
        out.push(runs::get(&**conn, &project, &id).await?);
    }
    Ok(out)
}

/// The agent-workspace client for a run: at the host its session is on,
/// or its profile's first for a run from before hosts were kept.
async fn client_of(pool: &Pool, keys: &KeyLookup, run: &Run) -> Result<Client, Error> {
    let profile = profile_of(pool, run).await?;
    let host = run
        .host
        .clone()
        .unwrap_or_else(|| profile.service_url.clone());
    profiles::client_at(&profile, &host, keys)
}

/// The provider profile a run uses.
async fn profile_of(pool: &Pool, run: &Run) -> Result<profiles::Profile, Error> {
    let profile_id = run
        .profile_id
        .as_deref()
        .ok_or_else(|| Error::Invalid("the run has no provider profile".into()))?;
    profiles::Store::new(pool.clone()).get(profile_id).await
}

/// A run's session events after `after`, oldest first, as agent-workspace
/// keeps them, and the `after` for the next page: what a run's page follows
/// while it runs. A run with no session yet has none. A run in a session
/// that serves several has its own turn's (RFC 0069): those after the run
/// before it in the session, up to its `turn.ended`.
pub async fn events(pool: &Pool, keys: &KeyLookup, run: &Run, after: i64) -> Result<Value, Error> {
    let Some(session_id) = run.session_id.as_deref() else {
        return Ok(json!({ "events": [], "next": after }));
    };
    let from = match &run.warm_from {
        Some(before) => {
            let conn = pool.get().await?;
            conn.query_one(
                "SELECT last_seq FROM agent_runtime.runs WHERE id::text = $1",
                &[before],
            )
            .await?
            .get::<_, i64>(0)
        }
        None => 0,
    };
    let after = after.max(from);
    let page = client_of(pool, keys, run)
        .await?
        .events(session_id, after)
        .await
        .map_err(|e| Error::Invalid(format!("reading the session: {e}")))?;
    let mut mine = Vec::new();
    for e in &page.events {
        mine.push(e);
        if let Some(turn) = run.session_turn
            && e.kind == "turn.ended"
            && e.data.as_ref().and_then(|d| d["turn"].as_i64()) == Some(i64::from(turn))
        {
            break;
        }
    }
    let next = mine.last().map(|e| e.seq).unwrap_or(after);
    let events: Vec<Value> = mine
        .iter()
        .map(|e| {
            json!({
                "seq": e.seq,
                "time": e.time,
                "source": e.source,
                "type": e.kind,
                "data": e.data,
            })
        })
        .collect();
    Ok(json!({ "events": events, "next": next }))
}

/// What a run's harness printed: the agent's own account, not evidence.
/// Empty before its session starts.
pub async fn output(pool: &Pool, keys: &KeyLookup, run: &Run) -> Result<String, Error> {
    let Some(session_id) = run.session_id.as_deref() else {
        return Ok(String::new());
    };
    let client = client_of(pool, keys, run).await?;
    let bytes = match run.session_turn {
        Some(turn) => client.turn_output(session_id, i64::from(turn)).await,
        None => client.output(session_id).await,
    }
    .map_err(|e| Error::Invalid(format!("reading the session: {e}")))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Ends a run through its own transaction.
async fn end(pool: &Pool, run: &Run, outcome: &str, reason: &str) -> Result<Run, Error> {
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let ended = runs::end(&tx, &system(), &run.project_id, &run.id, outcome, reason).await?;
    tx.commit().await?;
    Ok(ended)
}

/// Starts a claimed run's session, or ends the run as `error` when it
/// cannot start. An agent with tools gets the gateway at `tools_url`, with
/// a token made for this run, and the run a grant for each key its
/// connector tools need. Answers the run as it then is.
///
/// Starting again after a crash between agent-workspace making the session
/// and the session's id being kept gets the session made the first time,
/// whose token the new hash does not match: that run's tool calls are then
/// refused, and it ends as its session does.
pub async fn start(
    pool: &Pool,
    keys: &KeyLookup,
    tools_url: &str,
    run: &Run,
) -> Result<Run, Error> {
    start_with(pool, keys, tools_url, run, None, None).await
}

/// [`start`], with the rooms a room run is given (RFC 0021), and the
/// broker its agent's skills are read through (RFC 0040). Without a
/// broker, a run whose agent names skills ends as an error saying so.
pub async fn start_with(
    pool: &Pool,
    keys: &KeyLookup,
    tools_url: &str,
    run: &Run,
    post: Option<&agent_post::store::Store>,
    files: Option<&crate::broker::Client>,
) -> Result<Run, Error> {
    let agent = {
        let conn = pool.get().await?;
        agents::get(&**conn, &run.project_id, &run.agent_id).await?
    };
    let profile = match profile_of(pool, run).await {
        Ok(p) => p,
        Err(e) => return end(pool, run, runs::outcome::FAILED, &e.to_string()).await,
    };
    // The thread its sandbox may be kept warm for, and the warm sandbox it
    // takes when one fits (RFC 0069): taken once, so a start repeated after
    // a crash takes the same one.
    let thread = crate::warm::thread_of(&agent.settings, run);
    let max_warm = {
        let conn = pool.get().await?;
        crate::warm::settings(&**conn, &run.project_id)
            .await?
            .max_warm
    };
    let thread = thread.filter(|_| max_warm > 0);
    let taken = match (&thread, &run.warm_from, &run.host) {
        (_, Some(_), _) => {
            let conn = pool.get().await?;
            let taken = taken_by(&**conn, run).await?;
            if taken.is_none() {
                // Ended while this server was away: the run starts afresh.
                conn.execute(
                    "UPDATE agent_runtime.runs SET warm_from = NULL, session_turn = NULL
                     WHERE id::text = $1",
                    &[&run.id],
                )
                .await?;
            }
            taken
        }
        (Some(thread), None, None) => {
            let mut conn = pool.get().await?;
            let tx = conn.transaction().await?;
            let taken = crate::warm::take(&tx, run, agent.revision, thread).await?;
            tx.commit().await?;
            taken
        }
        _ => None,
    };
    // The host it runs on, one of its profile's, kept with the run: placed
    // once, so a start repeated after a crash goes to the same host.
    let host = match (&taken, &run.host) {
        (Some(t), _) => t.host.clone(),
        (None, Some(host)) => host.clone(),
        (None, None) => match &run.host {
            Some(host) => host.clone(),
            None if profile.service_url == crate::host_pool::POOL_URL => {
                // The pool's ready hosts with room (RFC 0062, section 4a). With
                // none, the run waits, saying so, and the pool starts a host;
                // the worker asks again each pass.
                let Some(host_pool) = crate::host_pool::get() else {
                    let why = format!(
                        "profile {:?} names the sandbox host pool, and this server has none: set FELLA_HETZNER_TOKEN",
                        profile.name
                    );
                    return end(pool, run, runs::outcome::FAILED, &why).await;
                };
                let conn = pool.get().await?;
                let room =
                    crate::host_pool::with_room(&**conn, host_pool.config.runs_per_host).await?;
                if room.is_empty() {
                    conn.execute(
                        "UPDATE agent_runtime.runs SET reason = $2 WHERE id::text = $1",
                        &[&run.id, &crate::host_pool::WAITING],
                    )
                    .await?;
                    return Ok(run.clone());
                }
                conn.execute(
                    "UPDATE agent_runtime.runs SET reason = '' WHERE id::text = $1",
                    &[&run.id],
                )
                .await?;
                let host = crate::sandbox_hosts::place(&**conn, run, &room).await?;
                // A warm sandbox on the host gives way to the run (RFC 0069).
                drop(conn);
                let mut conn = pool.get().await?;
                let tx = conn.transaction().await?;
                crate::warm::make_room(&tx, &host, host_pool.config.runs_per_host).await?;
                tx.commit().await?;
                host
            }
            None => {
                let conn = pool.get().await?;
                crate::sandbox_hosts::place(&**conn, run, &profile.hosts).await?
            }
        },
    };
    let client = match profiles::client_at(&profile, &host, keys) {
        Ok(c) => c,
        Err(e) => return end(pool, run, runs::outcome::FAILED, &e.to_string()).await,
    };
    let tools_given = {
        let conn = pool.get().await?;
        gateway::tools_of(&**conn, run).await?
    };
    if let Err(e) = connectors::grant_run(
        pool,
        &run.project_id,
        &run.id,
        agent.settings.run_minutes,
        &tools_given,
    )
    .await
    {
        return end(
            pool,
            run,
            runs::outcome::FAILED,
            &format!("granting its keys: {e}"),
        )
        .await;
    }
    // A guarded agent's commands are decided by the gateway before they
    // run (RFC 0066), so its session is given the gateway, tools or not.
    let has_tools = !tools_given.is_empty();
    let guarded = guarded(&agent.settings, run);
    let tools = if has_tools || guarded {
        let (token, hash) = gateway::new_token()?;
        let conn = pool.get().await?;
        conn.execute(
            "UPDATE agent_runtime.runs SET tool_token_hash = $2 WHERE id::text = $1",
            &[&run.id, &hash],
        )
        .await?;
        Some(ToolService {
            url: tools_url.to_string(),
            token,
        })
    } else {
        None
    };
    // The files it was given (RFC 0022): fetched by its session with a
    // token of their own, and outside content, so what it writes is
    // marked as drawing on it.
    let given = {
        let conn = pool.get().await?;
        crate::uploads::of_run(&**conn, &run.id).await?
    };
    // Its agent's skills (RFC 0040), read now so a missing one ends the
    // run before its session is asked for.
    // Or its own, fewer (RFC 0043).
    let names = run.skills.as_ref().unwrap_or(&agent.settings.skills);
    let (skill_files, homes) = if names.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        // From the library first (RFC 0052), which needs no file store.
        match crate::skills::resolve(pool, files, &run.project_id, names).await {
            Ok(f) => f,
            Err(e) => {
                return end(
                    pool,
                    run,
                    runs::outcome::FAILED,
                    &format!("giving its skills: {e}"),
                )
                .await;
            }
        }
    };
    // One token fetches both its inputs and its skills.
    let fetch_token = if given.is_empty() && skill_files.is_empty() {
        None
    } else {
        let (token, hash) = gateway::new_token()?;
        let stored: Vec<String> = skill_files.iter().map(|f| f.stored.clone()).collect();
        let mut conn = pool.get().await?;
        let tx = conn.transaction().await?;
        tx.execute(
            "UPDATE agent_runtime.runs SET inputs_token_hash = $2,
                 skill_files = CASE WHEN cardinality($3::text[]) = 0 THEN NULL ELSE $3 END
             WHERE id::text = $1",
            &[&run.id, &hash, &stored],
        )
        .await?;
        if !skill_files.is_empty() {
            // A skill from a plugin nobody checked is outside content
            // (RFC 0053): the run sends only through a person, as when a
            // file is given to it.
            let library: Vec<String> = homes
                .iter()
                .filter(|(_, h)| matches!(h, crate::skills::Home::Library(_)))
                .map(|(n, _)| n.clone())
                .collect();
            let untrusted =
                crate::plugins::untrusted_skills(&*tx, &run.project_id, &library).await?;
            if !untrusted.is_empty() {
                tx.execute(
                    "UPDATE agent_runtime.runs SET memory_untrusted = true WHERE id::text = $1",
                    &[&run.id],
                )
                .await?;
            }
            crate::skills::record(
                &tx,
                &system(),
                &run.project_id,
                &run.id,
                &homes,
                &skill_files,
                &untrusted,
            )
            .await?;
        }
        tx.commit().await?;
        Some(token)
    };
    let skills = fetch_token
        .as_ref()
        .filter(|_| !skill_files.is_empty())
        .map(|token| Skills {
            token: token.clone(),
            files: crate::skills::manifest_files(&skill_files, |n| {
                skills_url(tools_url, &run.id, n)
            }),
        });
    let inputs = if given.is_empty() {
        None
    } else {
        let token = fetch_token.clone().unwrap_or_default();
        let conn = pool.get().await?;
        conn.execute(
            "UPDATE agent_runtime.runs SET memory_untrusted = true WHERE id::text = $1",
            &[&run.id],
        )
        .await?;
        let files = given
            .iter()
            .zip(crate::uploads::input_names(&given))
            .enumerate()
            .map(|(n, (u, name))| {
                json!({
                    "name": name,
                    "url": inputs_url(tools_url, &run.id, n),
                    "bytes": u.bytes,
                    "sha256": u.sha256,
                    "type": u.kind,
                })
            })
            .collect();
        Some(Inputs { token, files })
    };
    let task = match crate::uploads::prompt_part(&given) {
        part if part.is_empty() => run.task.clone(),
        part => format!("{}\n\n{part}", run.task),
    };
    // The conversation it continues, given as one (RFC 0014); like memory,
    // it never stops a run.
    let summary_run = conversation::is_summary(run);
    // A room run is given the room in place of a conversation (RFC 0021);
    // like memory, it never stops a run.
    let room = match post {
        Some(store) => match crate::rooms::context(store, pool, run).await {
            Ok(r) => r,
            Err(e) => {
                eprintln!("fella-server: the room of run {}: {e}", run.id);
                None
            }
        },
        None => None,
    };
    // A brief's run is given the brief in place of a conversation
    // (RFC 0025); like memory, it never stops a run.
    let room = match room {
        Some(r) => Some(r),
        None => {
            let conn = pool.get().await?;
            match crate::briefs::context(&**conn, run).await {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("fella-server: the brief of run {}: {e}", run.id);
                    None
                }
            }
        }
    };
    let exchanges = {
        let conn = pool.get().await?;
        match conversation::of(&**conn, run).await {
            Ok(c) => c,
            Err(e) => {
                eprintln!("fella-server: the conversation of run {}: {e}", run.id);
                conversation::Conversation::default()
            }
        }
    };
    if exchanges.outside() {
        // An answer that drew on outside content taints what the run
        // writes, as an untrusted note in its pack does.
        let conn = pool.get().await?;
        conn.execute(
            "UPDATE agent_runtime.runs SET memory_untrusted = true WHERE id::text = $1",
            &[&run.id],
        )
        .await?;
    }
    // What another agent passes on may hold a stranger's words too. When
    // that cannot be told, the run is taken to have been given some.
    {
        let conn = pool.get().await?;
        let passed_on = memory::passed_on(&**conn, run).await.unwrap_or_else(|e| {
            eprintln!("fella-server: what run {} was passed: {e}", run.id);
            true
        });
        if passed_on {
            memory::mark_task_outside(&**conn, &run.id).await?;
        }
    }
    // Memory never stops a run: a pack that cannot be built is left out.
    // A summary run is given its task alone.
    let memory = if summary_run {
        Ok(String::new())
    } else {
        memory::pack(pool, run, exchanges.is_empty()).await
    };
    let memory = match memory {
        Ok(text) => text,
        Err(e) => {
            eprintln!("fella-server: memory: the pack of run {}: {e}", run.id);
            String::new()
        }
    };
    // The agent's core notes, given to every run but a summary run's
    // (RFC 0014 step 3).
    // The project's notes come first (RFC 0031): they are the same for
    // every agent.
    let notes = if summary_run {
        String::new()
    } else {
        let conn = pool.get().await?;
        let project = crate::core_notes::project(&**conn, &run.project_id)
            .await
            .map(|n| crate::core_notes::project_text(&n.text))
            .unwrap_or_default();
        let own = crate::core_notes::of(&**conn, &run.project_id, &run.agent_id)
            .await
            .map(|n| crate::core_notes::text(&n.text))
            .unwrap_or_default();
        // The index of its notes (RFC 0034 step 2): never stops a run.
        let index = if crate::memory::is_off(&**conn, run).await.unwrap_or(false) {
            String::new()
        } else {
            crate::notes::index(&**conn, &run.project_id, &run.agent_id)
                .await
                .unwrap_or_default()
        };
        [project, own, index]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    };
    let prompt = if summary_run {
        run.task.clone()
    } else {
        prompt(
            &agent.settings,
            &notes,
            &memory,
            &room.unwrap_or_else(|| conversation::text(&exchanges)),
            &task,
            &tools_given,
        )
    };
    // Kept before the session is made, so a run with a session always has
    // its prompt; a start repeated after a crash keeps the first, which is
    // what the session made then was given.
    {
        let conn = pool.get().await?;
        conn.execute(
            "UPDATE agent_runtime.runs SET prompt = coalesce(prompt, $2) WHERE id::text = $1",
            &[&run.id, &prompt],
        )
        .await?;
    }
    let warm = thread.as_ref().map(|_| agents::warm(&agent.settings));
    let manifest = manifest(
        run,
        &agent.settings,
        tools.as_ref(),
        inputs.as_ref(),
        skills.as_ref(),
        warm,
    );
    // In a warm sandbox, the run is the session's next turn. A sandbox that
    // cannot take it is ended, and the run starts in one of its own: being
    // warm never fails a run.
    if let Some(t) = &taken {
        let turn = CreateTurnRequest {
            manifest,
            prompt,
            idempotency_key: Some(format!("run-{}", run.id)),
        };
        match client.create_turn(&t.session_id, &turn).await {
            Ok(_) => {
                let conn = pool.get().await?;
                conn.execute(
                    "UPDATE agent_runtime.runs SET session_id = $2,
                         last_seq = (SELECT w.last_seq FROM agent_runtime.runs w
                                     WHERE w.id::text = $3)
                     WHERE id::text = $1 AND status = 'running'",
                    &[&run.id, &t.session_id, &t.warm_from],
                )
                .await?;
                return runs::get(&**conn, &run.project_id, &run.id).await;
            }
            Err(e) => {
                eprintln!(
                    "fella-server: run {}: the warm sandbox {} refused it: {e}",
                    run.id, t.id
                );
                let fresh = {
                    let mut conn = pool.get().await?;
                    let tx = conn.transaction().await?;
                    crate::warm::release(&tx, run, crate::warm::reason::REFUSED).await?;
                    tx.execute(
                        "UPDATE agent_runtime.runs SET warm_from = NULL, session_turn = NULL,
                             host = NULL, prompt = NULL
                         WHERE id::text = $1",
                        &[&run.id],
                    )
                    .await?;
                    let fresh = runs::get(&*tx, &run.project_id, &run.id).await?;
                    tx.commit().await?;
                    fresh
                };
                // Its carried outside content stays: it was marked so.
                return Box::pin(start_with(pool, keys, tools_url, &fresh, post, files)).await;
            }
        }
    }
    if warm.is_some() {
        let conn = pool.get().await?;
        conn.execute(
            "UPDATE agent_runtime.runs SET session_turn = 1 WHERE id::text = $1",
            &[&run.id],
        )
        .await?;
    }
    let request = CreateSessionRequest {
        manifest,
        prompt,
        output_format: "stream-json".into(),
        // The service's upstream the profile names (agent-workspace RFC
        // 0010); empty takes the service's default.
        upstream: profile.upstream.clone(),
        idempotency_key: Some(format!("run-{}", run.id)),
    };
    let session = match client.create_session(&request).await {
        Ok(s) => s,
        Err(e) => {
            return end(
                pool,
                run,
                runs::outcome::FAILED,
                &format!("starting the session: {e}"),
            )
            .await;
        }
    };
    let conn = pool.get().await?;
    conn.execute(
        "UPDATE agent_runtime.runs SET session_id = $2 WHERE id::text = $1 AND status = 'running'",
        &[&run.id, &session.id],
    )
    .await?;
    runs::get(&**conn, &run.project_id, &run.id).await
}

/// The warm sandbox a run took before a restart, if it has it still.
async fn taken_by<C: tokio_postgres::GenericClient>(
    c: &C,
    run: &Run,
) -> Result<Option<crate::warm::Taken>, Error> {
    let row = c
        .query_opt(
            "SELECT id::text, session_id, host, turns FROM agent_runtime.warm_sandboxes
             WHERE last_run_id::text = $1 AND busy AND ended_at IS NULL",
            &[&run.id],
        )
        .await?;
    Ok(row.map(|r| crate::warm::Taken {
        id: r.get(0),
        session_id: r.get(1),
        host: r.get(2),
        turn: r.get(3),
        warm_from: run.warm_from.clone().unwrap_or_default(),
    }))
}

/// Copies a session's events from where the run stopped, once over: each
/// metered reply into the ledger, and the run's place, in one transaction
/// per page. Answers whether the run's part of the session has ended: the
/// session, or, in a session serving several runs, the run's turn, with
/// what `turn.ended` said (RFC 0069). Nothing after that is the run's.
pub async fn copy_events(pool: &Pool, client: &Client, run: &Run) -> Result<Copied, Error> {
    let session_id = run
        .session_id
        .as_deref()
        .ok_or_else(|| Error::Invalid("the run has no session".into()))?;
    let group = {
        let conn = pool.get().await?;
        org::member(&**conn, &run.project_id, &run.agent_id)
            .await?
            .place
            .group_id
            .unwrap_or_default()
    };
    let mut after = run.last_seq;
    let mut ended = false;
    let mut turn_end = None;
    loop {
        let page = client.events(session_id, after).await.map_err(|e| {
            if e.is_not_found() {
                Error::NotFound("session".into())
            } else {
                Error::Invalid(format!("reading the session: {e}"))
            }
        })?;
        if page.events.is_empty() || ended {
            return Ok(Copied { ended, turn_end });
        }
        let mut conn = pool.get().await?;
        let tx = conn.transaction().await?;
        for event in &page.events {
            if ended {
                break;
            }
            if event.kind == "budget.consumed" {
                let d = event.data.clone().unwrap_or(Value::Null);
                let occurred_at = DateTime::parse_from_rfc3339(&event.time)
                    .map(|t| t.with_timezone(&Utc))
                    .map_err(|e| Error::Invalid(format!("event {}: its time: {e}", event.seq)))?;
                let int = |v: &Value| v.as_i64().unwrap_or(0);
                ledger::record(
                    &*tx,
                    &ledger::Entry {
                        company_id: run.project_id.clone(),
                        session_id: session_id.to_string(),
                        seq: event.seq,
                        run_id: run.id.clone(),
                        agent_id: run.agent_id.clone(),
                        department_id: group.clone(),
                        model: d["model"].as_str().unwrap_or("").to_string(),
                        input_tokens: int(&d["usage"]["input_tokens"]),
                        output_tokens: int(&d["usage"]["output_tokens"]),
                        cache_read_tokens: int(&d["usage"]["cache_read_input_tokens"]),
                        cache_write_tokens: int(&d["usage"]["cache_creation_input_tokens"]),
                        cost_usd: d["cost_usd"].as_f64().unwrap_or(0.0),
                        notional: false,
                        price_unknown: d["price_unknown"].as_bool().unwrap_or(false),
                        occurred_at,
                    },
                )
                .await?;
            }
            ended = ended || event.kind == "session.ended";
            if let Some(turn) = run.session_turn
                && event.kind == "turn.ended"
            {
                let data = event.data.clone().unwrap_or(Value::Null);
                if data["turn"].as_i64() == Some(i64::from(turn)) {
                    ended = true;
                    turn_end = Some(data);
                }
            }
            after = after.max(event.seq);
        }
        tx.execute(
            "UPDATE agent_runtime.runs SET last_seq = GREATEST(last_seq, $2) WHERE id::text = $1",
            &[&run.id, &after],
        )
        .await?;
        tx.commit().await?;
    }
}

/// What copying a run's events found.
pub struct Copied {
    /// Whether the run's part of its session has ended.
    pub ended: bool,
    /// What `turn.ended` said of the run's turn, in a session serving
    /// several runs.
    pub turn_end: Option<Value>,
}

/// Why a run on the `claude-code` harness fails where Claude Code was never
/// installed.
const NO_CLAUDE_CODE: &str = "Claude Code is not installed where this agent's sandbox runs. \
    A server installs it only when asked: set FELLA_CLAUDE_CODE=on with Docker Compose, \
    sandbox.claudeCode=true with Helm, or FELLA_HOST_CLAUDE_CODE=on for hosts on demand, \
    then start it again. On a laptop, run `make image` in your agent-workspace folder.";

/// Why a run fails where its agent needs a sandbox and there is no Docker to
/// make one in.
const NO_DOCKER: &str = "This agent works in a sandbox, which needs Docker, and Docker is not \
    installed or not running where agents run. Install or open Docker and run it again, or \
    use the `talk` harness, which needs no sandbox.";

/// What a session's outcome means for its run.
pub fn outcome_of(session_outcome: &str, error: &str) -> (&'static str, String) {
    match session_outcome {
        "completed" => (runs::outcome::DONE, String::new()),
        "budget_exhausted" => (
            runs::outcome::BUDGET_EXCEEDED,
            "the run spent its budget".into(),
        ),
        "revoked" => (runs::outcome::CANCELLED, "its session was stopped".into()),
        // agent-workspace ends a session whose duration ran out as
        // `expired` (RFC 0039).
        "expired" => (
            runs::outcome::TIMED_OUT,
            "the run reached its time limit".into(),
        ),
        other if error.is_empty() => (runs::outcome::FAILED, format!("the session ended: {other}")),
        // No published image holds Claude Code, so Docker looks for one nobody
        // made and answers "pull access denied", which misleads.
        _ if error.contains("Unable to find image 'agent-workspace/claude-code:latest'") => {
            (runs::outcome::FAILED, NO_CLAUDE_CODE.into())
        }
        _ if error.contains("docker not found on PATH")
            || error.contains("Cannot connect to the Docker daemon")
            || error.contains("failed to connect to the docker API") =>
        {
            (runs::outcome::FAILED, NO_DOCKER.into())
        }
        other => (
            runs::outcome::FAILED,
            format!("the session ended: {other}: {error}"),
        ),
    }
}

/// Follows a run once: stops its session when the run was stopped here,
/// copies new events, and when the session has ended, keeps the agent's
/// answer and ends the run with the session's outcome. Answers whether the
/// run is finished with.
pub async fn step(
    pool: &Pool,
    keys: &KeyLookup,
    tools_url: &str,
    run_id: &str,
    project_id: &str,
) -> Result<bool, Error> {
    let run = {
        let conn = pool.get().await?;
        runs::get(&**conn, project_id, run_id).await?
    };
    let client = match client_of(pool, keys, &run).await {
        Ok(c) => c,
        Err(e) => {
            end(pool, &run, runs::outcome::FAILED, &e.to_string()).await?;
            return Ok(true);
        }
    };
    let Some(session_id) = run.session_id.clone() else {
        // Claimed but never started: start it again; the run's id makes
        // that safe.
        if run.status == "running" {
            start(pool, keys, tools_url, &run).await?;
        }
        return Ok(run.status == "ended");
    };
    if run.status == "ended" {
        // Stopped here, by a person, a key or the kill switch: stop its
        // session too. Revoking twice is harmless. A warm sandbox it was
        // in goes with it.
        let _ = client.revoke(&session_id).await;
        release(pool, &run).await?;
        return Ok(true);
    }
    match copy_events(pool, &client, &run).await {
        Ok(Copied { ended: false, .. }) => Ok(false),
        Ok(Copied { turn_end, .. }) => {
            let session = client
                .session(&session_id)
                .await
                .map_err(|e| Error::Invalid(format!("reading the session: {e}")))?;
            let out = match run.session_turn {
                Some(turn) => client.turn_output(&session_id, i64::from(turn)).await,
                None => client.output(&session_id).await,
            };
            if let Ok(out) = out {
                let answer = answer(run.harness.as_deref().unwrap_or("pi"), &out);
                let conn = pool.get().await?;
                conn.execute(
                    "UPDATE agent_runtime.runs SET answer = $2 WHERE id::text = $1",
                    &[&run.id, &answer],
                )
                .await?;
            }
            // A turn's own outcome, in a session serving several runs.
            let (outcome, reason) = match &turn_end {
                Some(t) => outcome_of(
                    t["outcome"].as_str().unwrap_or(""),
                    t["error"].as_str().unwrap_or(""),
                ),
                None => outcome_of(&session.outcome, &session.error),
            };
            finish(pool, &run, &client, &session, outcome, &reason).await?;
            Ok(true)
        }
        Err(Error::NotFound(_)) => {
            end(
                pool,
                &run,
                runs::outcome::INTERRUPTED,
                "agent-workspace no longer knows the session",
            )
            .await?;
            release(pool, &run).await?;
            Ok(true)
        }
        Err(e) => Err(e),
    }
}

/// Ends a run whose part of its session ended, and keeps its sandbox warm
/// when it completed, its session waits idle, and its thread is one its
/// agent keeps (RFC 0069); in one transaction, so the sandbox is offered
/// only once the run has ended. A session left idle that is not kept is
/// ended.
async fn finish(
    pool: &Pool,
    run: &Run,
    client: &Client,
    session: &agent_workspace::Session,
    outcome: &str,
    reason: &str,
) -> Result<(), Error> {
    let idle = session.status == agent_workspace::status::IDLE;
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    runs::end(&tx, &system(), &run.project_id, &run.id, outcome, reason).await?;
    let mut kept = false;
    if idle && outcome == runs::outcome::DONE {
        let agent = agents::get(&*tx, &run.project_id, &run.agent_id).await?;
        let thread = crate::warm::thread_of(&agent.settings, run);
        // A tree's sandbox is kept only for a lead: a run that started
        // children, or one that went on in its tree's sandbox.
        let tree = match &thread {
            Some(t) if t.starts_with("lane:") && run.warm_from.is_none() => {
                tx.query_one(
                    "SELECT EXISTS (SELECT 1 FROM agent_runtime.runs WHERE parent_run_id::text = $1)",
                    &[&run.id],
                )
                .await?
                .get(0)
            }
            _ => true,
        };
        if let Some(thread) = thread.filter(|_| tree) {
            let now = Utc::now();
            let at = |t: &Option<String>, minutes: i64| {
                t.as_deref()
                    .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                    .map(|t| t.with_timezone(&Utc))
                    .unwrap_or(now + chrono::Duration::minutes(minutes))
            };
            let outside = memory::tainted(&*tx, run).await?
                || tx
                    .query_one(
                        "SELECT warm_outside FROM agent_runtime.runs WHERE id::text = $1",
                        &[&run.id],
                    )
                    .await?
                    .get::<_, bool>(0);
            kept = crate::warm::keep(
                &tx,
                &crate::warm::Kept {
                    run,
                    revision: run.revision.unwrap_or(agent.revision),
                    thread: &thread,
                    session_id: &session.id,
                    host: run.host.as_deref().unwrap_or_default(),
                    outside,
                    idle_until: at(
                        &session.idle_until,
                        i64::from(agents::warm(&agent.settings)),
                    ),
                    life_ends_at: at(&session.life_ends_at, crate::warm::LIFE_MINUTES),
                },
            )
            .await?;
        }
    }
    if !kept {
        // Its session ended, or ends now: a warm sandbox it was in goes.
        crate::warm::release(&tx, run, crate::warm::reason::FAILED).await?;
    }
    tx.commit().await?;
    if idle && !kept {
        let _ = client.end_session(&session.id).await;
    }
    Ok(())
}

/// Ends the warm sandbox a run had taken, when the run ended some other
/// way than its turn completing: its session has ended or is revoked.
async fn release(pool: &Pool, run: &Run) -> Result<(), Error> {
    if run.warm_from.is_none() && run.session_turn.is_none() {
        return Ok(());
    }
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    crate::warm::release(&tx, run, crate::warm::reason::FAILED).await?;
    tx.commit().await?;
    Ok(())
}

/// The harnesses that reach the tool service through `aw-tool` from their
/// bash tool rather than as tools of their own: pi has no MCP client.
/// Kodelet is given the tools by agent-workspace's extension once its
/// built-in tools have a level (agent-workspace's RFC 0029), which every
/// session now sets.
const SHELL_TOOLS: &[&str] = &["pi"];

/// The harness of a talk session (agent-workspace's RFC 0019): no sandbox
/// and no harness, for an agent that only talks and uses tools.
pub const TALK: &str = "talk";

/// The harness's final reply, from its stream-json output.
pub fn answer(harness: &str, out: &[u8]) -> String {
    texts(harness, out).join("\n\n")
}

/// Each text the harness wrote for people, in order, from its
/// stream-json output: what a run's AG-UI text messages carry (RFC 0015).
pub fn texts(harness: &str, out: &[u8]) -> Vec<String> {
    let mut texts: Vec<String> = Vec::new();
    // goose streams each message in pieces that carry the message's id:
    // the id of the message the last text belongs to (RFC 0026 step 6).
    let mut goose_message: Option<String> = None;
    for line in String::from_utf8_lossy(out).lines() {
        let Ok(e) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match harness {
            // agent-workspace gives Kodelet's answer in Claude Code's shape.
            "claude-code" | "kodelet" if e["type"] == "result" => {
                if let Some(s) = e["result"].as_str() {
                    texts.push(s.to_string());
                }
            }
            "opencode" if e["type"] == "text" => {
                if let Some(s) = e["part"]["text"].as_str() {
                    texts.push(s.to_string());
                }
            }
            TALK if e["type"] == "text" => {
                if let Some(s) = e["text"].as_str()
                    && !s.trim().is_empty()
                {
                    texts.push(s.to_string());
                }
            }
            "pi" if e["type"] == "agent_end" => {
                for m in e["messages"].as_array().into_iter().flatten() {
                    if m["role"] != "assistant" {
                        continue;
                    }
                    for c in m["content"].as_array().into_iter().flatten() {
                        if let Some(s) = c["text"].as_str()
                            && c["type"] == "text"
                            && !s.trim().is_empty()
                        {
                            texts.push(s.to_string());
                        }
                    }
                }
            }
            "goose" if e["type"] == "message" && e["message"]["role"] == "assistant" => {
                let id = e["message"]["id"].as_str().map(str::to_string);
                for c in e["message"]["content"].as_array().into_iter().flatten() {
                    let Some(s) = c["text"].as_str().filter(|_| c["type"] == "text") else {
                        continue;
                    };
                    match texts.last_mut() {
                        Some(last) if id.is_some() && id == goose_message => last.push_str(s),
                        _ => {
                            texts.push(s.to_string());
                            goose_message = id.clone();
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if harness == "goose" {
        texts.retain(|t| !t.trim().is_empty());
    }
    texts
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A catalog tool with a name, words and, when given, a schema.
    fn tool(name: &str, about: &str, schema: Value) -> agents::Tool {
        agents::Tool {
            name: name.into(),
            description: about.into(),
            input_schema: schema,
            ..Default::default()
        }
    }

    fn settings(harness: &str) -> agents::Settings {
        agents::Settings {
            instructions: "Write the weekly digest.".into(),
            harness: harness.into(),
            ..Default::default()
        }
    }

    #[test]
    fn gooses_texts_are_its_messages_joined() {
        let out = br#"{"type":"message","message":{"id":"a","role":"assistant","content":[{"type":"thinking","thinking":"Hm."}]}}
{"type":"message","message":{"id":"a","role":"assistant","content":[{"type":"text","text":"Let me "}]}}
{"type":"message","message":{"id":"a","role":"assistant","content":[{"type":"text","text":"look."},{"type":"toolRequest","id":"c1"}]}}
{"type":"message","message":{"id":"u","role":"user","content":[{"type":"toolResponse","id":"c1"}]}}
{"type":"message","message":{"id":"b","role":"assistant","content":[{"type":"text","text":"Open "}]}}
{"type":"message","message":{"id":"b","role":"assistant","content":[{"type":"text","text":"9 to 5."}]}}
{"type":"message","message":{"id":"c","role":"assistant","content":[{"type":"text","text":"  "}]}}
{"type":"complete","total_tokens":9}"#;
        assert_eq!(texts("goose", out), ["Let me look.", "Open 9 to 5."]);
        assert_eq!(answer("goose", out), "Let me look.\n\nOpen 9 to 5.");
    }

    #[test]
    fn pis_prompt_lists_its_tools_before_memory() {
        let tools = [
            tool(
                "posts.publish",
                "Publish a post.",
                json!({ "type": "object", "properties": { "text": { "type": "string" } } }),
            ),
            tool("notes.read", "Read the desk's notes.", Value::Null),
        ];
        let p = prompt(
            &settings("pi"),
            "The desk's notes.",
            "What you remember.",
            "",
            "Draft it.",
            &tools,
        );
        let list = p.find("These are the tools you may use").expect("the list");
        assert!(p.find("The desk's notes.").unwrap() < list, "{p}");
        assert!(list < p.find("What you remember.").unwrap(), "{p}");
        // Sorted by name, each with its arguments; no schema takes any object.
        let read = p
            .find("- `notes.read`: Read the desk's notes.")
            .expect("notes.read");
        let publish = p
            .find("- `posts.publish`: Publish a post.")
            .expect("posts.publish");
        assert!(read < publish, "{p}");
        assert!(p.contains(r#"Arguments: {"type":"object"}"#), "{p}");
        assert!(p.contains(r#""text":{"type":"string"}"#), "{p}");
        // It calls them at once: no listing step.
        assert!(p.contains("aw-tool project notes.read '"), "{p}");
        assert!(!p.contains("lists the ones you may use"), "{p}");
    }

    #[test]
    fn a_harness_with_mcp_is_told_its_tools_prefix_only() {
        let tools = [tool("posts.publish", "Publish a post.", Value::Null)];
        let p = prompt(&settings("claude-code"), "", "", "", "Draft it.", &tools);
        assert!(
            p.ends_with("the tools whose names start with `project_` are the ones you may use."),
            "{p}"
        );
        assert!(!p.contains("posts.publish"), "{p}");
        // No tools, no word of them.
        let p = prompt(&settings("pi"), "", "", "", "Draft it.", &[]);
        assert!(!p.contains("Tools:"), "{p}");
    }

    #[test]
    fn a_sessions_outcome_becomes_the_runs() {
        assert_eq!(outcome_of("completed", "").0, "done");
        assert_eq!(outcome_of("budget_exhausted", "").0, "budget_exceeded");
        assert_eq!(outcome_of("revoked", "").0, "cancelled");
        assert_eq!(
            outcome_of("expired", ""),
            ("timed_out", "the run reached its time limit".to_string())
        );
        let (o, why) = outcome_of("failed", "the harness crashed");
        assert_eq!(
            (o, why.as_str()),
            ("failed", "the session ended: failed: the harness crashed")
        );
    }

    #[test]
    fn a_missing_claude_code_says_how_to_turn_it_on() {
        // Docker's words, as a server with Claude Code off gave them.
        let docker = |name: &str| {
            format!(
                "error: docker run: exit status 125: Unable to find image \
                 'agent-workspace/{name}:latest' locally\ndocker: Error response from daemon: \
                 pull access denied for agent-workspace/{name}, repository does not exist"
            )
        };
        let (o, why) = outcome_of("error", &docker("claude-code"));
        assert_eq!(o, "failed");
        assert!(why.contains("FELLA_CLAUDE_CODE=on"), "{why}");
        assert!(!why.contains("pull access denied"), "{why}");
        // Another harness's image is published: Docker's reason is the one to read.
        let (_, why) = outcome_of("error", &docker("pi"));
        assert!(why.contains("pull access denied"), "{why}");
    }

    #[test]
    fn a_missing_docker_is_said_in_plain_words() {
        for error in [
            "docker not found on PATH",
            "docker network: exit status 1: Cannot connect to the Docker daemon at unix:///x",
        ] {
            let (o, why) = outcome_of("error", error);
            assert_eq!(o, "failed");
            assert!(why.contains("needs Docker"), "{why}");
        }
    }

    #[test]
    fn the_answer_is_the_harnesss_last_words() {
        let pi = br#"{"type":"agent_end","messages":[{"role":"user","content":[{"type":"text","text":"task"}]},{"role":"assistant","content":[{"type":"text","text":"Here is the draft."}]}]}"#;
        assert_eq!(answer("pi", pi), "Here is the draft.");
        assert_eq!(
            answer("claude-code", br#"{"type":"result","result":"Done."}"#),
            "Done."
        );
        assert_eq!(
            answer("kodelet", br#"{"type":"result","result":"Sent."}"#),
            "Sent."
        );
        assert_eq!(answer("pi", b"not json\n"), "");
        let talk = b"{\"type\":\"text\",\"text\":\"Let me look.\"}\n{\"type\":\"text\",\"text\":\"One story waits.\"}\n";
        assert_eq!(texts(TALK, talk), ["Let me look.", "One story waits."]);
    }
}
