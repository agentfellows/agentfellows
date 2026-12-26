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

mod check;
mod choice;
mod flatten;
mod js;
mod markdown;
mod rules;
mod salvage;
mod text;

pub use check::{check, model_messages, repair_message};
pub use choice::{ChoiceError, ChoiceErrorCode, choice_message};
pub use flatten::{A2UI_VERSION, CATALOG_ID, DEFAULT_SURFACE_ID, flatten, flatten_components};
pub use salvage::{EMPTY_FALLBACK, Fallback, fallback, salvage, salvage_json};
pub use text::text_form;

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
