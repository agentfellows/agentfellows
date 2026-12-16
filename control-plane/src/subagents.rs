//! Subagents (RFC 0067): an agent hands a piece of its task to a child run
//! of itself with the tool `subagent_run`, and the call answers with the
//! child's answer. With `agent`, the child is a run of one of its helpers
//! instead, another agent of the project with its own settings (RFC 0068).
//!
//! The child is asked for as an application asks for one (RFC 0041), marked
//! `subagent` and `awaited`, and queued in the scheduler as any run is: it
//! takes a place under every limit its agent falls under. The call then
//! holds, polling the child each second, for at most [`WAIT`] or the
//! parent's time left. It gives up at once when the child cannot start for
//! a full limit, since the parent waiting holds a place the child may
//! need; the child's answer then comes as RFC 0041's wake. `awaited`
//! decides which of the two gives it: [`crate::runs`] wakes no one for an
//! awaited child, and the call clears `awaited` only while the child has
//! not ended.

use std::time::Duration;

use deadpool_postgres::Pool;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_postgres::GenericClient;

use crate::Error;
use crate::agents::{self, Agent, Settings, Tool};
use crate::audit::Actor;
use crate::runs::{self, Run};
use crate::wakes;

/// The tool's name.
pub const TOOL: &str = "subagent_run";

/// The longest a call holds for its child (RFC 0067 section 3): below the
/// 5 minutes the harnesses give one tool call, OpenCode's a limit of its
/// own, so the call always answers before the harness gives up on it.
pub const WAIT: Duration = Duration::from_secs(270);

/// How often the call looks at its child.
const POLL: Duration = Duration::from_secs(1);

/// The most of a child's answer the call gives back, in characters.
const ANSWER_MAX: usize = 16_000;

/// The tool, as a run whose agent's subagents are the server's is given it.
/// `subagent_run`'s description: what it does, then when to use it and
/// when not to.
const SUBAGENT_GUIDANCE: &str = "Hand a piece of your task to a subagent: a run of your own \
agent, in a sandbox and context of its own, that does `task` and gives you its answer. \
Several may run at once.

Use it when your task has separate pieces that each take real work, such as reading \
several long sources or looking into several questions, and the pieces do not need each \
other's results; or when a piece would fill your context with material you will not need \
afterwards, only its result.

Do not use it for a step you can do yourself in one or two tool calls, or for pieces that \
depend on each other: a subagent starts with nothing of your context, so it costs time and \
tokens before it begins. Write its `task` to stand alone, with everything it needs to know.

Its answer comes back in this call. If it is still working after a few minutes, or waits \
for a place to run, the call says so and its answer comes to you later as a new task: go on \
with the rest of your work, or finish, rather than wait for it.";

/// The tool for an agent with no helpers.
pub fn tool() -> Tool {
    tool_with(&[])
}

/// An agent's helpers as its runs are given them (RFC 0068): each one's
/// current settings, in the order the agent names them. A helper since
/// deleted, retired or left without an `about` line is left out.
pub async fn helpers_of<C: GenericClient>(
    c: &C,
    project_id: &str,
    settings: &Settings,
) -> Result<Vec<Agent>, Error> {
    let mut helpers = Vec::new();
    for id in &settings.helpers {
        match agents::get(c, project_id, id).await {
            Ok(h) if h.settings.about.is_some() && h.member.status != "retired" => helpers.push(h),
            Ok(_) | Err(Error::NotFound(_) | Error::Invalid(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(helpers)
}

/// The tool, with `agent` and the helpers' lines when there are helpers:
/// the model chooses one from its line, as Claude Code's model chooses a
/// kind of subagent from its description (RFC 0068 section 3).
pub fn tool_with(helpers: &[Agent]) -> Tool {
    let mut description = SUBAGENT_GUIDANCE.to_string();
    let mut properties = json!({
        "task": {
            "type": "string",
            "description": "What the subagent is to do, with everything it needs to know: it sees nothing of your context."
        },
        "tools": {
            "type": "array", "items": { "type": "string" },
            "description": "The tools it may call, each one of yours. Leave out for all of yours."
        },
        "skills": {
            "type": "array", "items": { "type": "string" },
            "description": "The skills it is given, each one of yours. Leave out for all of yours."
        }
    });
    if !helpers.is_empty() {
        description.push_str(
            "\n\nYou may hand a piece to yourself, leaving out `agent`, or to one of these \
             agents, naming it in `agent`. Each has its own instructions, model and tools, \
             and does the piece as it is set up to:",
        );
        for h in helpers {
            let about = h.settings.about.as_deref().unwrap_or_default();
            description.push_str(&format!("\n- {}: {about}", h.member.place.name));
        }
        let names: Vec<&str> = helpers
            .iter()
            .map(|h| h.member.place.name.as_str())
            .collect();
        properties["agent"] = json!({
            "type": "string", "enum": names,
            "description": "The agent to hand the piece to. Leave out to hand it to yourself."
        });
        properties["tools"]["description"] =
            json!("The tools it may call, each one of its agent's. Leave out for all of them.");
        properties["skills"]["description"] =
            json!("The skills it is given, each one of its agent's. Leave out for all of them.");
    }
    Tool {
        name: TOOL.into(),
        kind: "library".into(),
        // What it does, and when it is worth it (RFC 0067 section 2): the
        // model decides for itself whether to split its task, from this
        // text, as Claude Code's model does from its subagent tool's. A
        // subagent's cost is its fresh start: with a 9B model, three small
        // lookups split took twice the time and four to five times the
        // tokens of doing them alone.
        description,
        outside: false,
        input_schema: json!({
            "type": "object",
            "properties": properties,
            "required": ["task"],
            "additionalProperties": false
        }),
        url: String::new(),
        needs_approval: false,
        // It acts on the server alone: the child's own calls are checked
        // as any run's are.
        sends: false,
        approval_hours: 0,
        decide_with: Default::default(),
    }
}

/// The run's tool a model means by `asked`. A harness shows the model each
/// tool under a name of its own: goose `project__web_fetch_47131dd2`,
/// OpenCode `project_web_fetch`, for `web.fetch`; the model passes that
/// name back. So the names are compared with every character but letters
/// and digits made `_`, goose's 8-hex suffix dropped, and the service's
/// prefix allowed. The longest tool that matches is meant: `notes.save`
/// rather than `save` for `project__notes_save`.
fn tool_named<'a>(asked: &str, has: &'a [String]) -> Option<&'a str> {
    if let Some(exact) = has.iter().find(|h| *h == asked) {
        return Some(exact);
    }
    let plain = |x: &str| -> String {
        x.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect()
    };
    let asked = plain(asked);
    // goose adds `_` and 8 hex digits to a tool's name.
    let unsuffixed = match asked.rsplit_once('_') {
        Some((head, tail)) if tail.len() == 8 && tail.chars().all(|c| c.is_ascii_hexdigit()) => {
            head.to_string()
        }
        _ => asked.clone(),
    };
    has.iter()
        .filter(|h| {
            let h = plain(h);
            [&asked, &unsuffixed]
                .iter()
                .any(|a| **a == h || a.ends_with(&format!("_{h}")))
        })
        .max_by_key(|h| h.len())
        .map(String::as_str)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    task: String,
    #[serde(default)]
    tools: Option<Vec<String>>,
    #[serde(default)]
    skills: Option<Vec<String>>,
    #[serde(default)]
    agent: Option<String>,
}

/// Starts a subagent for `run` and answers with what became of it. A
/// refusal the agent can act on is `Ok(Err(why))`; `Err` is the server's
/// own failure.
pub async fn call(
    pool: &Pool,
    scheduler: Option<&wakes::Runtime>,
    run: &Run,
    arguments: &Value,
) -> Result<Result<Value, String>, Error> {
    let args: Arguments = match serde_json::from_value(arguments.clone()) {
        Ok(a) => a,
        Err(e) => return Ok(Err(format!("{TOOL}'s arguments: {e}"))),
    };
    let child = match start(pool, run, &args).await? {
        Ok(child) => child,
        Err(why) => return Ok(Err(why)),
    };
    // Held at once, as an application's refused child is: it never ran.
    if child.status == "ended" {
        return Ok(Ok(ended(&child)));
    }
    wait(pool, scheduler, run, &child.id).await.map(Ok)
}

/// Checks the call and asks for the child, in one transaction that holds
/// the parent's row, so calls made at once count each other.
async fn start(pool: &Pool, run: &Run, args: &Arguments) -> Result<Result<Run, String>, Error> {
    if run.subagent {
        return Ok(Err("a subagent cannot start subagents".into()));
    }
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    tx.execute(
        "SELECT 1 FROM agent_runtime.runs WHERE id::text = $1 FOR UPDATE",
        &[&run.id],
    )
    .await?;
    let agent = agents::get(&*tx, &run.project_id, &run.agent_id).await?;
    if agents::subagents(&agent.settings) != agents::SUBAGENTS_SERVER {
        return Ok(Err("this agent's subagents are not the server's".into()));
    }
    let most = agent
        .settings
        .max_subagents
        .unwrap_or(agents::MAX_SUBAGENTS);
    let going: i64 = tx
        .query_one(
            "SELECT count(*) FROM agent_runtime.runs
             WHERE parent_run_id::text = $1 AND subagent AND status <> 'ended'",
            &[&run.id],
        )
        .await?
        .get(0);
    if going >= i64::from(most) {
        return Ok(Err(format!(
            "this run already has {going} subagents going, the most at once; \
             wait for one to end"
        )));
    }
    // The child's agent: this one, or the helper `agent` names. A copy of
    // this agent is given only what this run has: the tools it may call,
    // less this tool and a brief's, and its skills. A helper is given its
    // own, since it is named to do what this agent cannot (RFC 0068).
    let (child_agent, has, skills_had, tools_default, skills_default) = match &args.agent {
        None => {
            let has: Vec<String> = crate::gateway::tools_of(&*tx, run)
                .await?
                .into_iter()
                .map(|t| t.name)
                .filter(|n| n != TOOL && !crate::briefs::is_tool(n))
                .collect();
            let skills = run.skills.clone().unwrap_or(agent.settings.skills.clone());
            (agent, has, skills, run.tools.clone(), run.skills.clone())
        }
        Some(asked) => {
            let helpers = helpers_of(&*tx, &run.project_id, &agent.settings).await?;
            let names: Vec<String> = helpers
                .iter()
                .map(|h| h.member.place.name.clone())
                .collect();
            // A name as the model gives it, matched as a tool's is.
            let Some(name) = tool_named(asked, &names).map(String::from) else {
                return Ok(Err(if names.is_empty() {
                    format!("{asked} is not a helper: this agent has none")
                } else {
                    format!(
                        "{asked} is not one of this agent's helpers: {}",
                        names.join(", ")
                    )
                }));
            };
            let Some(helper) = helpers.into_iter().find(|h| h.member.place.name == name) else {
                return Ok(Err(format!("{asked} is not one of this agent's helpers")));
            };
            let has = helper.settings.tools.clone().unwrap_or_default();
            let skills = helper.settings.skills.clone();
            (helper, has, skills, None, None)
        }
    };
    let whose = if args.agent.is_some() {
        format!("{} does not have", child_agent.member.place.name)
    } else {
        "this run may not give".into()
    };
    let tools = match &args.tools {
        Some(asked) => {
            let mut given = Vec::new();
            for t in asked {
                match tool_named(t, &has) {
                    Some(name) => given.push(name.to_string()),
                    None => return Ok(Err(format!("{whose} the tool {t}"))),
                }
            }
            Some(given)
        }
        None => tools_default,
    };
    let skills = match &args.skills {
        Some(asked) => {
            if let Some(s) = asked.iter().find(|s| !skills_had.contains(s)) {
                return Ok(Err(format!("{whose} the skill {s}")));
            }
            Some(asked.clone())
        }
        None => skills_default,
    };
    let limits = runs::Limits {
        tools,
        skills,
        ..Default::default()
    };
    let actor = Actor {
        kind: "agent".into(),
        id: run.agent_id.clone(),
    };
    let child = match runs::request_subagent(
        &tx,
        &actor,
        run,
        &child_agent.member.id,
        &args.task,
        &limits,
    )
    .await
    {
        Ok(child) => child,
        // What an application's request would be refused for: the budget,
        // the day's runs, a hold, the task's length.
        Err(Error::Invalid(why) | Error::Forbidden(why) | Error::NotFound(why)) => {
            return Ok(Err(why));
        }
        Err(e) => return Err(e),
    };
    wakes::queue(&tx, &child, None, None).await?;
    tx.commit().await?;
    Ok(Ok(child))
}

/// Holds until the child ends, cannot start, the wait is over or the
/// parent has ended.
async fn wait(
    pool: &Pool,
    scheduler: Option<&wakes::Runtime>,
    run: &Run,
    child_id: &str,
) -> Result<Value, Error> {
    let left = crate::gateway::time_left(pool, run).await?.max(0.0);
    let deadline = tokio::time::Instant::now() + WAIT.min(Duration::from_secs_f64(left));
    loop {
        let (mut child, parent) = {
            let conn = pool.get().await?;
            (
                runs::get(&**conn, &run.project_id, child_id).await?,
                runs::get(&**conn, &run.project_id, &run.id).await?,
            )
        };
        if child.status == "ended" {
            return given(pool, run, &child).await;
        }
        // The harness that made the call is gone: the child's end wakes
        // the parent's agent, as `awaited` no longer holds it back.
        if parent.status == "ended" {
            return give_up(pool, run, child, None).await;
        }
        if child.status == "queued"
            && let Some(scheduler) = scheduler
        {
            crate::limits::waiting(scheduler, std::slice::from_mut(&mut child)).await?;
            if let Some(full) = child.waiting_for.clone() {
                return give_up(pool, run, child, Some(full)).await;
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return give_up(pool, run, child, None).await;
        }
        tokio::time::sleep(POLL).await;
    }
}

/// Stops holding for a child that has not ended: its answer will wake the
/// parent. Cleared only while the child has not ended, so a child that
/// ended in between gives its answer here instead.
async fn give_up(
    pool: &Pool,
    run: &Run,
    child: Run,
    waiting_for: Option<String>,
) -> Result<Value, Error> {
    let cleared = {
        let conn = pool.get().await?;
        conn.execute(
            "UPDATE agent_runtime.runs SET awaited = false
             WHERE id::text = $1 AND status <> 'ended'",
            &[&child.id],
        )
        .await?
    };
    if cleared == 0 {
        let child = {
            let conn = pool.get().await?;
            runs::get(&**conn, &run.project_id, &child.id).await?
        };
        return given(pool, run, &child).await;
    }
    let mut out = json!({ "run_id": child.id, "status": child.status });
    out["note"] = match waiting_for {
        Some(full) => {
            out["waiting_for"] = json!(full);
            json!(
                "The subagent waits for a free place under a full limit. \
                 Its answer will come to you in a later message when it ends."
            )
        }
        None => json!(
            "The subagent is still working. Its answer will come to you in a later \
             message when it ends."
        ),
    };
    Ok(out)
}

/// The answer of a child that ended while the call held for it. A child
/// that read outside content passes it on in its answer, so the parent is
/// then marked as given untrusted content (RFC 0050), as its wake would
/// have marked the run it started.
async fn given(pool: &Pool, run: &Run, child: &Run) -> Result<Value, Error> {
    let conn = pool.get().await?;
    if crate::memory::tainted(&**conn, child).await? {
        crate::memory::mark_untrusted(&**conn, &run.id).await?;
    }
    Ok(ended(child))
}

/// What the call says of a child that ended.
fn ended(child: &Run) -> Value {
    let answer: String = child.answer.chars().take(ANSWER_MAX).collect();
    let mut out = json!({
        "run_id": child.id,
        "outcome": child.outcome.as_deref().unwrap_or("ended"),
        "answer": answer,
    });
    if answer.len() < child.answer.len() {
        out["cut"] = json!(true);
    }
    if !child.reason.is_empty() {
        out["reason"] = json!(child.reason);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::tool_named;

    fn has() -> Vec<String> {
        ["web.fetch", "notes.save", "save", "kb.search"]
            .map(String::from)
            .to_vec()
    }

    #[test]
    fn a_tool_is_found_under_the_name_its_harness_gave_it() {
        let has = has();
        for (asked, want) in [
            ("web.fetch", "web.fetch"),
            ("project__web_fetch_47131dd2", "web.fetch"),
            ("project_web_fetch", "web.fetch"),
            ("web_fetch", "web.fetch"),
            ("project__notes_save_0a1b2c3d", "notes.save"),
            ("save", "save"),
        ] {
            assert_eq!(tool_named(asked, &has), Some(want), "{asked}");
        }
    }

    #[test]
    fn a_tool_the_run_does_not_have_is_not_found() {
        let has = has();
        for asked in [
            "orders.get",
            "project__orders_get_47131dd2",
            "fetch",
            "webfetch",
        ] {
            assert_eq!(tool_named(asked, &has), None, "{asked}");
        }
    }
}
