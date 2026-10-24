//! The server's own tools, of kind `library`: actions on the server's own
//! records that an agent may be given, done inside the gateway with no
//! webhook and no key. A project adds one by name, as a connector's action,
//! and its description and schema come from here.
//!
//! The first is `escalation_answer`: an agent woken for an escalation
//! answers it, saying what it did or why the work can stay as it is.

use deadpool_postgres::Pool;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Error;
use crate::audit::Actor;
use crate::escalations;
use crate::runs::Run;

/// One of the server's own tools.
pub struct LibraryTool {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
}

/// Every one of the server's own tools.
pub fn all() -> Vec<LibraryTool> {
    vec![LibraryTool {
        name: "escalation_answer",
        description: "Answers an escalation you were woken for, which ends it: say what you did \
                      about the stuck work, or why it can stay as it is.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "escalation_id": { "type": "string", "description": "The escalation's id, from your task." },
                "answer": { "type": "string", "description": "What you did, or why it can stay, in up to 1,000 characters." },
            },
            "required": ["escalation_id", "answer"],
            "additionalProperties": false,
        }),
    }]
}

/// The server's tool called `name`, if it has one.
pub fn find(name: &str) -> Option<LibraryTool> {
    all().into_iter().find(|t| t.name == name)
}

#[derive(Deserialize)]
struct Answer {
    escalation_id: String,
    answer: String,
}

/// Does a call of the server's tool `name` for `run`. A refusal the agent
/// can act on, such as an escalation not given to it, is the call's
/// answer; only the database failing is an error.
pub async fn call(
    pool: &Pool,
    run: &Run,
    name: &str,
    arguments: &Value,
) -> Result<Result<Value, String>, Error> {
    match name {
        "escalation_answer" => {
            let a: Answer = match serde_json::from_value(arguments.clone()) {
                Ok(a) => a,
                Err(e) => return Ok(Err(format!("escalation_answer's arguments: {e}"))),
            };
            let agent = Actor {
                kind: "agent".into(),
                id: run.agent_id.clone(),
            };
            let mut conn = pool.get().await?;
            let tx = conn.transaction().await?;
            let answered =
                escalations::answer(&tx, &agent, &run.project_id, &a.escalation_id, &a.answer)
                    .await;
            match answered {
                Ok(e) => {
                    tx.commit().await?;
                    Ok(Ok(json!({ "escalation_id": e.id, "status": e.status })))
                }
                Err(Error::Invalid(why) | Error::Forbidden(why) | Error::NotFound(why)) => {
                    Ok(Err(why))
                }
                Err(e) => Err(e),
            }
        }
        other => Ok(Err(format!(
            "{other} is not one of the server's own tools; a library tool must be one of: {}",
            all().iter().map(|t| t.name).collect::<Vec<_>>().join(", ")
        ))),
    }
}
