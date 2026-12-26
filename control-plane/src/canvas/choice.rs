//! A person's choice, made into the agent's next message. The drawer raises
//! an action carrying the block's id and the option's id; they are looked up
//! in the answer's messages, so the agent is told the question and the
//! option's title and not just an id:
//!
//! ```text
//! You asked: Which database should we use? The person chose: Postgres [pg] (your recommendation).
//! You asked: Which database should we use? The person chose: SQLite [sqlite] (you recommended Postgres).
//! ```
//!
//! A person may also choose none of the options and may add a note. The
//! note is their own words, so it is quoted and labelled and never run
//! together with the server's sentence. An id or block the answer does not
//! have is an error, never a guess. A port of `kit/choice.js` and
//! `renderer/choice-context.js`.

use std::fmt;

use serde_json::Value;

use super::NOTE_MAX;
use super::js::{self, text_of, trim};

/// Why a choice was refused. The codes are stable (`choiceErrorCodes` in
/// `conformance.json`); the sentence is for a person or a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoiceErrorCode {
    /// The action or its context is not shaped as the drawer sends them.
    BadAction,
    /// The surface has no block with that id.
    UnknownBlock,
    /// The action's name is not `decide` or `confirm`.
    UnknownAction,
    /// `decide` was sent for a Confirm, or `confirm` for a Decision.
    WrongBlockKind,
    /// "None of these" was chosen on a Confirm, which does not offer it.
    DeclineNotOffered,
    /// The chosen option is not one of the block's options.
    UnknownOption,
}

impl ChoiceErrorCode {
    /// The code as the conformance file and the API write it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BadAction => "bad_action",
            Self::UnknownBlock => "unknown_block",
            Self::UnknownAction => "unknown_action",
            Self::WrongBlockKind => "wrong_block_kind",
            Self::DeclineNotOffered => "decline_not_offered",
            Self::UnknownOption => "unknown_option",
        }
    }
}

/// A choice that cannot be turned into a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceError {
    pub code: ChoiceErrorCode,
    pub message: String,
}

impl fmt::Display for ChoiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for ChoiceError {}

fn refuse<T>(code: ChoiceErrorCode, message: String) -> Result<T, ChoiceError> {
    Err(ChoiceError { code, message })
}

/// What a person answered: an option's id or none of them, and a note.
struct Answer {
    /// `None` is "None of these".
    choice: Option<String>,
    note: Option<String>,
}

/// A note as it is kept: text only, trimmed and cut to [`NOTE_MAX`]
/// characters. Anything that is not text is no note, and so is nothing.
fn clean_note(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    // Counting characters, not bytes, so a cut never splits an emoji.
    let cut: String = trim(text).chars().take(NOTE_MAX).collect();
    let cut = trim(&cut);
    (!cut.is_empty()).then(|| cut.to_string())
}

/// Reads an answer from what a host hands over: a plain option id, or an
/// object that either has a `choice` or has `declined: true` and no choice.
fn read_context(value: &Value) -> Option<Answer> {
    if let Some(choice) = value.as_str() {
        return Some(Answer {
            choice: Some(choice.to_string()),
            note: None,
        });
    }
    let fields = value.as_object()?;
    let note = clean_note(&value["note"]);
    match fields.get("declined") {
        Some(Value::Bool(true)) => match fields.get("choice") {
            None | Some(Value::Null) => Some(Answer { choice: None, note }),
            Some(_) => None,
        },
        None | Some(Value::Bool(false)) => Some(Answer {
            choice: Some(fields.get("choice")?.as_str()?.to_string()),
            note,
        }),
        Some(_) => None,
    }
}

/// The context a person's choice is kept as: `{ choice, declined?, note? }`
/// with the note cleaned as [`clean_note`] cleans it, so the same words are
/// kept whoever sent them. Only those three properties are allowed, and a
/// plain option id is not accepted here: the endpoint's body is an object.
pub fn kept_context(body: &Value) -> Result<Value, ChoiceError> {
    let refused = || {
        ChoiceError {
        code: ChoiceErrorCode::BadAction,
        message: "The body must be { \"choice\": \"<an option id>\" } or, for \"None of these\", { \"choice\": null, \"declined\": true }, each with an optional \"note\" of text, and no other property.".to_string(),
    }
    };
    let fields = body.as_object().ok_or_else(refused)?;
    if fields
        .keys()
        .any(|k| !matches!(k.as_str(), "choice" | "declined" | "note"))
    {
        return Err(refused());
    }
    let answer = read_context(body).ok_or_else(refused)?;
    let mut kept = serde_json::Map::new();
    match answer.choice {
        Some(choice) => {
            kept.insert("choice".into(), Value::String(choice));
        }
        None => {
            kept.insert("choice".into(), Value::Null);
            kept.insert("declined".into(), Value::Bool(true));
        }
    }
    if let Some(note) = answer.note {
        kept.insert("note".into(), Value::String(note));
    }
    Ok(Value::Object(kept))
}

/// The block an action is about. Where a block was sent twice, the later one counts.
fn find_component<'a>(
    messages: &'a [Value],
    surface_id: &str,
    component_id: &str,
) -> Option<&'a Value> {
    let mut found = None;
    for message in messages {
        if message["updateComponents"]["surfaceId"].as_str() != Some(surface_id) {
            continue;
        }
        for component in message["updateComponents"]["components"]
            .as_array()
            .map_or(&[][..], Vec::as_slice)
        {
            if component["id"].as_str() == Some(component_id) {
                found = Some(component);
            }
        }
    }
    found
}

/// The agent's next message for a choice. `action` is what the drawer raised
/// (`{ name, surfaceId, sourceComponentId, context }`, the context being
/// `{ choice, declined?, note? }`) and `messages` are the answer's A2UI
/// messages as [`super::flatten`] made them.
///
/// The checks run in this order and the first to fail gives the code: the
/// shape of the action and its context, the block, the action's name, the
/// kind of block, a way out on a Confirm, the option.
pub fn choice_message(action: &Value, messages: &[Value]) -> Result<String, ChoiceError> {
    let (Some(name), Some(surface_id), Some(component_id), Some(answer)) = (
        action["name"].as_str(),
        action["surfaceId"].as_str(),
        action["sourceComponentId"].as_str(),
        read_context(&action["context"]),
    ) else {
        return refuse(
            ChoiceErrorCode::BadAction,
            "The action needs a name, a surfaceId and a sourceComponentId, all text, and a context: either { \"choice\": \"<an option id>\" } or, for \"None of these\", { \"choice\": null, \"declined\": true }, each with an optional \"note\".".to_string(),
        );
    };
    let Some(block) = find_component(messages, surface_id, component_id) else {
        return refuse(
            ChoiceErrorCode::UnknownBlock,
            format!("There is no block \"{component_id}\" on the surface \"{surface_id}\"."),
        );
    };

    let wanted = match name {
        "decide" => "Decision",
        "confirm" => "Confirm",
        _ => {
            return refuse(
                ChoiceErrorCode::UnknownAction,
                format!(
                    "The action \"{name}\" is not one the canvas raises. They are \"decide\" and \"confirm\"."
                ),
            );
        }
    };
    let kind = text_of(&block["component"]);
    if kind != wanted {
        return refuse(
            ChoiceErrorCode::WrongBlockKind,
            format!(
                "The action \"{name}\" is for a {wanted}, but \"{}\" is a {kind}.",
                text_of(&block["id"])
            ),
        );
    }

    // The options the person could pick, with the titles they saw.
    let options: Vec<(String, String)> = if kind == "Decision" {
        block["options"]
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|o| (text_of(&o["id"]), js::to_js_string(&o["title"])))
            .collect()
    } else {
        vec![
            ("proceed".to_string(), "Go ahead".to_string()),
            ("stop".to_string(), "Stop".to_string()),
        ]
    };
    let question = trim(&js::to_js_string(&block["question"])).to_string();
    let asked = if question.ends_with(['.', '?', '!']) {
        question
    } else {
        format!("{question}.")
    };

    // The note is quoted with JSON's rules, so a quote mark or a line break
    // in it cannot end the quotation early and pass for the server's words.
    let said = |note: &str| format!(" Their note: {}", Value::String(note.to_string()));

    let Some(choice) = answer.choice else {
        if kind != "Decision" {
            return refuse(
                ChoiceErrorCode::DeclineNotOffered,
                format!(
                    "\"None of these\" is only offered by a Decision, and \"{}\" is a {kind}. Its options are \"proceed\" and \"stop\".",
                    text_of(&block["id"])
                ),
            );
        }
        let after = answer
            .note
            .as_deref()
            .map_or(" They gave no reason.".to_string(), said);
        return Ok(format!(
            "You asked: {asked} The person chose none of your options.{after}"
        ));
    };

    let Some((id, title)) = options.iter().find(|(id, _)| *id == choice) else {
        let listed: Vec<String> = options.iter().map(|(id, _)| format!("\"{id}\"")).collect();
        return refuse(
            ChoiceErrorCode::UnknownOption,
            format!(
                "\"{choice}\" is not an option of \"{}\". The options are: {}.",
                text_of(&block["id"]),
                listed.join(", ")
            ),
        );
    };

    let recommended = &block["recommended"];
    let advice = if recommended.as_str() == Some(id.as_str()) {
        "your recommendation".to_string()
    } else {
        // The recommended option's title when it is one of the options, and
        // otherwise what was written there.
        let named = options
            .iter()
            .find(|(other, _)| recommended.as_str() == Some(other.as_str()));
        match named {
            Some((_, title)) => format!("you recommended {title}"),
            None if recommended.is_null() => "you recommended undefined".to_string(),
            None => format!("you recommended {}", js::to_js_string(recommended)),
        }
    };
    let note = answer.note.as_deref().map_or(String::new(), said);
    Ok(format!(
        "You asked: {asked} The person chose: {title} [{id}] ({advice}).{note}"
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_kept_context_is_cleaned_and_has_no_other_property() {
        assert_eq!(
            kept_context(&json!({ "choice": "pg", "note": "  Fine.  " })).unwrap(),
            json!({ "choice": "pg", "note": "Fine." })
        );
        // A note of nothing but spaces is no note; a decline is told as one.
        assert_eq!(
            kept_context(&json!({ "choice": null, "declined": true, "note": "  " })).unwrap(),
            json!({ "choice": null, "declined": true })
        );
        assert_eq!(
            kept_context(&json!({ "declined": true })).unwrap(),
            json!({ "choice": null, "declined": true })
        );
        let long = "é".repeat(1_500);
        let kept = kept_context(&json!({ "choice": "pg", "note": long })).unwrap();
        assert_eq!(kept["note"].as_str().unwrap().chars().count(), NOTE_MAX);
        for bad in [
            json!("pg"),
            json!({ "choice": null }),
            json!({ "choice": "pg", "declined": true }),
            json!({ "choice": "pg", "other": 1 }),
            json!({ "choice": 3 }),
        ] {
            let refused = kept_context(&bad).unwrap_err();
            assert_eq!(refused.code, ChoiceErrorCode::BadAction, "{bad}");
        }
    }
}
