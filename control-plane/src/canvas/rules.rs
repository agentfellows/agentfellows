//! The rules a JSON Schema cannot hold: totals over the whole answer (blocks
//! and chart points), one question to a canvas, option ids that repeat, a
//! title that is only a way out, and a recommendation that must name one of
//! the options. A port of the second half of agent-canvas's `kit/check.js`.
//!
//! The rules walk the answer as far as its shape allows and skip what they
//! cannot read, so a model hears about a wrong recommendation in the same
//! round as a misspelt property, not one round later.

use serde_json::Value;

use super::js;
use super::{MAX_BLOCKS, MAX_POINTS, Problem};

/// What the walk counts as it goes.
#[derive(Default)]
struct Walk {
    problems: Vec<Problem>,
    blocks: usize,
    points: usize,
    questions: usize,
}

/// Every problem the code-only rules find in a `show` input.
pub fn code_problems(input: &Value) -> Vec<Problem> {
    let mut walk = Walk::default();
    walk.list(&input["blocks"], "blocks", "/blocks");
    if walk.blocks > MAX_BLOCKS {
        walk.add("/blocks", "too_many_blocks", format!(
            "blocks: an answer holds at most {MAX_BLOCKS} blocks in all, counting those inside sections, but this one has {}. Show less, or give the rest as text.",
            walk.blocks
        ));
    }
    if walk.points > MAX_POINTS {
        walk.add("/blocks", "too_many_points", format!(
            "blocks: all the charts together hold at most {MAX_POINTS} points, but this answer has {}. Use fewer points, or a table.",
            walk.points
        ));
    }
    walk.problems
}

impl Walk {
    fn add(&mut self, path: &str, code: &'static str, message: String) {
        self.problems.push(Problem {
            path: path.to_string(),
            code,
            message,
        });
    }

    /// Walks a list of blocks. `path` is the readable path (`blocks[1].children`)
    /// and `pointer` the same place as a JSON Pointer.
    fn list(&mut self, list: &Value, path: &str, pointer: &str) {
        let Some(blocks) = list.as_array() else {
            return;
        };
        for (i, block) in blocks.iter().enumerate() {
            // A value that is not an object is the schema's to refuse. (An
            // array counts as a block here, as it does in the kit.)
            if !block.is_object() && !block.is_array() {
                continue;
            }
            self.blocks += 1;
            let name = match &block["component"] {
                Value::Null => "undefined".to_string(),
                other => js::to_js_string(other),
            };
            let place = format!("{path}[{i}] ({name})");
            let at = format!("{pointer}/{i}");
            self.block(block, &name, &place, &at);
            if name == "Section" {
                self.list(
                    &block["children"],
                    &format!("{path}[{i}].children"),
                    &format!("{at}/children"),
                );
            }
        }
    }

    fn block(&mut self, block: &Value, name: &str, place: &str, at: &str) {
        if name == "Chart"
            && let Some(series) = block["series"].as_array()
        {
            self.points += series
                .iter()
                .map(|s| s["points"].as_array().map_or(0, Vec::len))
                .sum::<usize>();
        }
        if name == "Decision" || name == "Confirm" {
            self.questions += 1;
            if self.questions > 1 {
                self.add(at, "second_question", format!(
                    "{place}: an answer may ask only one question, and this is another. Show one question, wait for the person's answer, then show the next in a new call to show"
                ));
            }
        }
        if name == "Decision" {
            self.decision(block, place, at);
        }
    }

    fn decision(&mut self, block: &Value, place: &str, at: &str) {
        let Some(options) = block["options"].as_array() else {
            return;
        };
        let ids: Vec<&str> = options.iter().filter_map(|o| o["id"].as_str()).collect();
        // Ids that appear again after their first time, each named once.
        let mut repeated: Vec<&str> = Vec::new();
        for (k, id) in ids.iter().enumerate() {
            if ids.iter().position(|other| other == id) != Some(k) && !repeated.contains(id) {
                repeated.push(id);
            }
        }
        if !repeated.is_empty() {
            let named: Vec<String> = repeated.iter().map(|id| format!("\"{id}\"")).collect();
            self.add(&format!("{at}/options"), "duplicate_option_id", format!(
                "{place}.options: ids must be different from each other, but {} appears more than once",
                named.join(", ")
            ));
        }
        for (k, option) in options.iter().enumerate() {
            if let Some(title) = option["title"]
                .as_str()
                .filter(|title| is_decline_phrase(title))
            {
                self.add(&format!("{at}/options/{k}/title"), "decline_title", format!(
                    "{place}.options[{k}].title: \"{title}\" is a way out, not an option. The canvas adds its own \"None of these\" button to every Decision, so leave this option out and offer only real alternatives"
                ));
            }
        }
        if let Some(recommended) = block["recommended"].as_str()
            && !ids.is_empty()
            && !ids.contains(&recommended)
        {
            let allowed: Vec<String> = ids.iter().map(|id| format!("\"{id}\"")).collect();
            self.add(&format!("{at}/recommended"), "unknown_option", format!(
                    "{place}.recommended: \"{recommended}\" is not one of the option ids. It must be exactly one of: {}",
                    allowed.join(", ")
                ));
        }
    }
}

/// Whether an option's title is only a way out, such as "None of these" or
/// "Something else". The canvas draws that choice itself, so an agent that
/// adds one gives the person two. A title that merely holds such words
/// ("Neither tabs nor spaces, use a formatter") is not caught: the whole
/// title is read, after the case and the punctuation are set aside.
pub fn is_decline_phrase(title: &str) -> bool {
    // Lower case; everything that is not a letter, a digit or a space becomes
    // a space; runs of spaces become one.
    let spaced: String = title
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || js::is_space(c) {
                c
            } else {
                ' '
            }
        })
        .collect();
    let words = spaced
        .split(js::is_space)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    const WHOLE: [&str; 11] = [
        "none",
        "neither",
        "nothing",
        "other",
        "others",
        "something else",
        "anything else",
        "something different",
        "another option",
        "no option",
        "no preference",
    ];
    if WHOLE.contains(&words.as_str()) {
        return true;
    }
    // "None of these", "Neither of them", "Not any of the options", with
    // anything after, as long as it does not run on from the last word.
    const LEADS: [&str; 4] = ["none", "neither", "not any", "not one"];
    const TAILS: [&str; 8] = [
        "these",
        "those",
        "them",
        "the above",
        "the options",
        "the choices",
        "the other",
        "my options",
    ];
    LEADS.iter().any(|lead| {
        TAILS.iter().any(|tail| {
            words
                .strip_prefix(&format!("{lead} of {tail}"))
                .is_some_and(|rest| {
                    !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                })
        })
    })
}
