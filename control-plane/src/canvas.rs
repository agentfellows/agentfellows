//! The canvas (RFC 0074): what an agent shows a person through the `show`
//! tool, as blocks the catalog names, and what the server does with them.
//!
//! This module is the Rust half of agent-canvas's kit. The catalog's files
//! are vendored in `canvas/results-v2/` and `conformance.json` there holds
//! this module to the same results as the kit's JavaScript, case by case
//! (`tests/canvas_conformance.rs`). Nothing here touches the database or
//! the server: each piece is a plain function of JSON in and out.
//!
//! - [`check`] says whether a `show` call is valid and, when it is not, every
//!   [`Problem`]; [`model_messages`] and [`repair_message`] write them for a
//!   model to repair from.
//! - [`flatten`] makes the nested answer into A2UI's flat messages.
//! - [`text_form`] writes those messages as Markdown.
//! - [`choice_message`] makes a person's choice into the agent's next message.
//! - [`salvage`] and [`fallback`] keep the words of an answer that failed
//!   twice.
//! - [`catalog_id`], [`instructions`], [`show_schema`] and
//!   [`SHOW_DESCRIPTION`] are what an agent with a catalog is given: the
//!   instructions for its prompt and the `show` tool.
//!
//! The server's side, the tool and what it keeps, is [`crate::canvases`].

mod check;
mod choice;
mod flatten;
mod js;
mod markdown;
mod rules;
mod salvage;
mod text;

pub use check::{check, model_messages, repair_message};
pub use choice::{ChoiceError, ChoiceErrorCode, choice_message, kept_context};
pub use flatten::{A2UI_VERSION, CATALOG_ID, DEFAULT_SURFACE_ID, flatten, flatten_components};
pub use salvage::{EMPTY_FALLBACK, Fallback, fallback, salvage, salvage_json};
pub use text::text_form;

/// The `show` tool's name.
pub const TOOL: &str = "show";

/// What the model reads to decide when to call `show`: agent-canvas's own
/// `SHOW_DESCRIPTION` (its `kit/tool.js`, commit `00c66ad`, the one the
/// vendored files come from), so what an agent reads is the same
/// everywhere. The vendored catalog holds the schema and the instructions
/// but not this sentence, so it is copied here.
pub const SHOW_DESCRIPTION: &str = "Shows your answer to the person as blocks on a canvas drawn in their own theme: a decision with your recommendation, a plan as milestones, a timeline, a table, a chart, a warning. \
Use it whenever the answer is a decision, a plan, a comparison, a sequence of events, a checklist or something to be careful about, instead of writing it as long text. \
For a short plain reply or routine progress, just answer in text. \
Open by naming what was asked, give the answer in one sentence, then say what happens next and who does it; put supporting detail after. \
A `Decision` offers two or three options with exactly one recommended, and each option says what follows if it is chosen. Never add a \"None of these\" option: the canvas adds it, with a note field. \
An answer holds at most one question (one `Decision` or `Confirm`, sections included): to ask two, show the first, wait for the answer, then show the next. \
Call it with `{\"blocks\": [...]}`: each block is an object with a `component` name and its properties, and blocks have no ids. A `Section` holds other blocks in its `children`. \
If the call is refused, the result lists what to fix: call `show` again with the whole corrected answer.";

/// The catalogs this server has, by the short name an agent's `canvas`
/// setting holds, each with its full id. A catalog is never taken away:
/// canvases made on it are still drawn and answered by its rules
/// (RFC 0074 section 7).
pub const CATALOGS: &[(&str, &str)] = &[("results/v2", CATALOG_ID)];

/// The short name of the newest catalog, which `canvas: on` stands for.
pub const NEWEST: &str = "results/v2";

/// The full id of the catalog called `name`, if the server has it.
pub fn catalog_id(name: &str) -> Option<&'static str> {
    CATALOGS
        .iter()
        .find(|(short, _)| *short == name)
        .map(|(_, id)| *id)
}

/// The catalog's instructions for the agent, vendored beside its schema:
/// the same text for every run on the catalog, so a model provider can
/// cache it.
pub fn instructions(name: &str) -> Option<&'static str> {
    match name {
        "results/v2" => Some(include_str!("../canvas/results-v2/instructions.md")),
        _ => None,
    }
}

/// The input schema of `show`, as a tool lists it: the catalog's own, whole.
/// `$schema` and `$id` are left out, as agent-canvas's kit leaves them, since
/// the `$ref`s inside all point within the schema and a stray `$id` can make
/// a client try to fetch an address.
pub fn show_schema() -> serde_json::Value {
    let mut schema: serde_json::Value =
        serde_json::from_str(check::SHOW_SCHEMA).expect("the vendored show.json is JSON");
    if let Some(object) = schema.as_object_mut() {
        object.remove("$schema");
        object.remove("$id");
    }
    schema
}

/// An answer holds at most this many blocks in all, counting those inside sections.
pub const MAX_BLOCKS: usize = 200;

/// All the charts of an answer together hold at most this many points.
pub const MAX_POINTS: usize = 1000;

/// A string in a block holds at most this many characters.
pub const MAX_STRING: usize = 10_000;

/// A person's note to a choice is cut to this many characters.
pub const NOTE_MAX: usize = 1000;

/// A model is told at most this many problems at once; the rest are counted.
pub const MAX_PROBLEMS_SHOWN: usize = 12;

/// One thing wrong with an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Where, as a JSON Pointer into the input. A missing or forbidden
    /// property is named by the path; a total over the whole answer is
    /// `/blocks`.
    pub path: String,
    /// Which rule, as a stable name (`too_many_rows`, `required`, ...). It
    /// does not depend on the wording below and may be stored.
    pub code: &'static str,
    /// A sentence for a model to repair from. It may be reworded in any release.
    pub message: String,
}
