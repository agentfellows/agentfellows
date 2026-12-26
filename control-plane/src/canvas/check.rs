//! The check of a `show` call: the catalog's JSON Schema first (with boon),
//! then the rules a schema cannot say ([`super::rules`]). Every problem has
//! a JSON Pointer `path`, a stable `code` and a `message` written for a
//! model to repair from.
//!
//! agent-canvas's check (`kit/check.js`) is the other implementation, and
//! `conformance.json` holds the two to the same paths and codes.

use std::collections::HashSet;
use std::sync::OnceLock;

use boon::{Compiler, Draft, ErrorKind, SchemaIndex, Schemas, ValidationError};
use serde_json::Value;

use super::rules::code_problems;
use super::{MAX_PROBLEMS_SHOWN, Problem};

/// The catalog's schema, vendored as data so the server needs no file at run time.
pub(super) const SHOW_SCHEMA: &str = include_str!("../../canvas/results-v2/show.json");

/// Where the compiled schema lives for boon (the schema's own `$id`).
const SHOW_URL: &str = "https://agentfellows.dev/canvas/catalogs/results/v2/show.json";

/// The block names the catalog allows, in the schema's order.
const BLOCK_NAMES: [&str; 14] = [
    "Section",
    "Text",
    "Callout",
    "Tags",
    "Highlight",
    "KeyFacts",
    "Table",
    "Chart",
    "Steps",
    "Timeline",
    "Milestones",
    "Progress",
    "Decision",
    "Confirm",
];

/// The schema compiled once, with its source for the sentences that name
/// what a block allows.
struct Catalog {
    schemas: Schemas,
    index: SchemaIndex,
    source: Value,
}

fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        // The schema is a file of this repository that a test compiles, so a
        // failure here is a bug in the vendored copy, never a bad input.
        let source: Value =
            serde_json::from_str(SHOW_SCHEMA).expect("the vendored show.json is JSON");
        let mut schemas = Schemas::new();
        let mut compiler = Compiler::new();
        compiler.set_default_draft(Draft::V2020_12);
        compiler
            .add_resource(SHOW_URL, source.clone())
            .expect("the vendored show.json can be added");
        let index = compiler
            .compile(SHOW_URL, &mut schemas)
            .expect("the vendored show.json compiles");
        Catalog {
            schemas,
            index,
            source,
        }
    })
}

/// Checks what an agent sent to `show`. `Ok` means the answer can be
/// flattened and drawn; otherwise every problem found is listed, once for
/// each path and code, in no promised order.
pub fn check(input: &Value) -> Result<(), Vec<Problem>> {
    let catalog = catalog();
    let mut found = Vec::new();
    if let Err(error) = catalog.schemas.validate(input, catalog.index) {
        collect(&error, input, catalog, &mut found);
    }
    found.extend(code_problems(input));

    // One problem for each path and code: where the schema and a code rule
    // say the same thing about the same place, the model hears it once.
    let mut seen = HashSet::new();
    found.retain(|problem| seen.insert((problem.path.clone(), problem.code)));
    if found.is_empty() { Ok(()) } else { Err(found) }
}

/// What a model is told: the problems' messages, each once, at most
/// [`MAX_PROBLEMS_SHOWN`] of them, then a line counting the rest.
pub fn model_messages(problems: &[Problem]) -> Vec<String> {
    let mut messages: Vec<String> = Vec::new();
    for problem in problems {
        if !messages.contains(&problem.message) {
            messages.push(problem.message.clone());
        }
    }
    if messages.len() > MAX_PROBLEMS_SHOWN {
        let more = messages.len() - MAX_PROBLEMS_SHOWN;
        messages.truncate(MAX_PROBLEMS_SHOWN);
        messages.push(format!(
            "...and {more} more problems of the same kinds. Fix the ones above first."
        ));
    }
    messages
}

/// What goes back to the agent as the tool's result after a failed check.
pub fn repair_message(messages: &[String]) -> String {
    let list: Vec<String> = messages.iter().map(|m| format!("- {m}")).collect();
    format!(
        "The canvas refused this call, so nothing was shown. Fix every problem below and call show again with the complete corrected answer.\n{}",
        list.join("\n")
    )
}

/// Turns boon's tree of causes into problems.
fn collect(error: &ValidationError, input: &Value, catalog: &Catalog, out: &mut Vec<Problem>) {
    let at = error.instance_location.to_string();
    match &error.kind {
        ErrorKind::OneOf(None) => one_of(error, &at, input, catalog, out),
        // A group, a schema or a reference only holds the real causes.
        _ if !error.causes.is_empty() => {
            for cause in &error.causes {
                collect(cause, input, catalog, out);
            }
        }
        kind => leaf(kind, error, &at, input, catalog, out),
    }
}

/// A block is one of fourteen. boon reports why each branch failed, but
/// only the branch the block's `component` names matters: the others fail
/// because the component is not theirs. A missing or unknown component is
/// one problem of its own.
fn one_of(
    error: &ValidationError,
    at: &str,
    input: &Value,
    catalog: &Catalog,
    out: &mut Vec<Problem>,
) {
    let Some(block) = input.pointer(at) else {
        return;
    };
    // A block that is not an object has its own `type` problem beside this one.
    if !block.is_object() {
        return;
    }
    let allowed = BLOCK_NAMES.join(", ");
    let here = readable_path(at, input);
    match block["component"].as_str() {
        None => out.push(Problem {
            path: at.to_string(),
            code: "missing_component",
            message: format!("{here}: every block needs a \"component\" naming its kind. It must be one of {allowed}"),
        }),
        Some(name) if !BLOCK_NAMES.contains(&name) => out.push(Problem {
            path: at.to_string(),
            code: "unknown_block",
            message: format!(
                "{here}: there is no block called {}. The component must be one of {allowed}",
                show(&Value::String(name.to_string()))
            ),
        }),
        Some(_) => {
            let component_at = format!("{at}/component");
            for branch in error.causes.iter().filter(|branch| !fails_at(branch, &component_at)) {
                collect(branch, input, catalog, out);
            }
        }
    }
}

/// Whether anything under `error` failed at the instance location `at`: the
/// branches of a block that is not the named one fail at its `component`.
fn fails_at(error: &ValidationError, at: &str) -> bool {
    (error.instance_location.to_string() == at && error.causes.is_empty())
        || error.causes.iter().any(|cause| fails_at(cause, at))
}

/// One failure of one keyword, as problems.
fn leaf(
    kind: &ErrorKind,
    error: &ValidationError,
    at: &str,
    input: &Value,
    catalog: &Catalog,
    out: &mut Vec<Problem>,
) {
    let here = readable_path(at, input);
    let shown_here = if here.is_empty() {
        "the input".to_string()
    } else {
        here.clone()
    };
    // The property an error is about, for the errors that name one.
    let inside = |name: &str| {
        if here.is_empty() {
            name.to_string()
        } else {
            format!("{here}.{name}")
        }
    };
    let value = input.pointer(at).unwrap_or(&Value::Null);
    // The last part of the path names what a limit is a limit of.
    let key = at.rsplit('/').next().unwrap_or("");
    let mut push = |path: String, code: &'static str, message: String| {
        out.push(Problem {
            path,
            code,
            message,
        })
    };

    match kind {
        ErrorKind::Required { want } => {
            for name in want {
                push(
                    format!("{at}/{}", escape_token(name)),
                    "required",
                    format!(
                        "{}: this is required but missing{}",
                        inside(name),
                        allowed_properties(error, catalog)
                    ),
                );
            }
        }
        ErrorKind::AdditionalProperties { got } => {
            for name in got {
                push(
                    format!("{at}/{}", escape_token(name)),
                    "additional_property",
                    format!(
                        "{}: this property is not allowed here{}",
                        inside(name),
                        allowed_properties(error, catalog)
                    ),
                );
            }
        }
        ErrorKind::Type { want, .. } => {
            let wanted = want
                .iter()
                .map(|t| t.to_string())
                .collect::<Vec<_>>()
                .join(" or ");
            // Small models often write a list as text that holds JSON. Say
            // plainly that the list itself is wanted.
            let hint = match value {
                Value::String(_) if wanted.contains("array") || wanted.contains("object") => {
                    format!(
                        ". Send the {} itself as JSON, not text that contains it",
                        if wanted.contains("array") {
                            "array"
                        } else {
                            "object"
                        }
                    )
                }
                _ => String::new(),
            };
            push(
                at.to_string(),
                "type",
                format!(
                    "{shown_here}: must be {}, but is {}{hint}",
                    article(&wanted),
                    kind_of(value)
                ),
            );
        }
        ErrorKind::Enum { want } => {
            let allowed: Vec<String> = want.iter().map(Value::to_string).collect();
            push(
                at.to_string(),
                "invalid_value",
                format!(
                    "{shown_here}: must be one of {}, but is {}",
                    allowed.join(", "),
                    show(value)
                ),
            );
        }
        ErrorKind::Const { want } => {
            push(
                at.to_string(),
                "invalid_value",
                format!("{shown_here}: must be {want}, but is {}", show(value)),
            );
        }
        ErrorKind::Pattern { .. } => {
            let help = parent_schema(error, catalog)
                .and_then(|schema| schema["description"].as_str().map(str::to_string))
                .unwrap_or_else(|| "It must match the pattern its property needs.".to_string());
            push(
                at.to_string(),
                "pattern",
                format!("{shown_here}: {} is not allowed. {help}", show(value)),
            );
        }
        ErrorKind::MaxLength { want, .. } => {
            let got = value.as_str().map_or(0, |s| s.chars().count());
            push(
                at.to_string(),
                "max_length",
                format!(
                    "{shown_here}: is too long. It may have at most {want} characters, but has {got}"
                ),
            );
        }
        ErrorKind::Minimum { want, .. } | ErrorKind::ExclusiveMinimum { want, .. } => {
            let how = if matches!(kind, ErrorKind::Minimum { .. }) {
                "at least"
            } else {
                "more than"
            };
            push(
                at.to_string(),
                "too_small",
                format!("{shown_here}: must be {how} {want}, but is {}", show(value)),
            );
        }
        ErrorKind::MinItems { got, want } => {
            let code = if key == "options" {
                "too_few_options"
            } else {
                "too_few_items"
            };
            let plural = if *want == 1 { "" } else { "s" };
            push(
                at.to_string(),
                code,
                format!(
                    "{shown_here}: must have at least {want} item{plural}, but has {got}{}",
                    decision_help(&here)
                ),
            );
        }
        ErrorKind::MaxItems { got, want } => {
            let code = match key {
                "options" => "too_many_options",
                "rows" => "too_many_rows",
                "points" => "too_many_points",
                "blocks" | "children" => "too_many_blocks",
                _ => "too_many_items",
            };
            push(
                at.to_string(),
                code,
                format!(
                    "{shown_here}: must have at most {want} items, but has {got}{}",
                    decision_help(&here)
                ),
            );
        }
        other => push(at.to_string(), "invalid", format!("{shown_here}: {other}")),
    }
}

/// `/blocks/2/options/0/id` as `blocks[2] (Decision).options[0].id`, naming a
/// block's kind where the path passes through one.
fn readable_path(pointer: &str, input: &Value) -> String {
    let mut node = Some(input);
    let mut out = String::new();
    for raw in pointer.split('/').skip(1) {
        let key = raw.replace("~1", "/").replace("~0", "~");
        node = node.and_then(|n| {
            n.get(key.as_str())
                .or_else(|| key.parse::<usize>().ok().and_then(|i| n.get(i)))
        });
        if !key.is_empty() && key.chars().all(|c| c.is_ascii_digit()) {
            out.push_str(&format!("[{key}]"));
        } else if out.is_empty() {
            out.push_str(&key);
        } else {
            out.push_str(&format!(".{key}"));
        }
        if let Some(component) = node
            .filter(|n| n.is_object())
            .and_then(|n| n["component"].as_str())
        {
            out.push_str(&format!(" ({component})"));
        }
    }
    out
}

/// A Decision's options are held to two or three, so a person can compare them.
fn decision_help(path: &str) -> &'static str {
    if path.ends_with(".options") {
        ". A Decision offers two or three options with exactly one recommended; keep the strongest. The canvas adds its own \"None of these\""
    } else {
        ""
    }
}

/// The schema an error was found in, looked up in the catalog's source.
fn parent_schema<'a>(error: &ValidationError, catalog: &'a Catalog) -> Option<&'a Value> {
    let (_, fragment) = error.schema_url.split_once('#')?;
    catalog.source.pointer(fragment)
}

/// ". The properties allowed here are: ..." for an error about properties.
fn allowed_properties(error: &ValidationError, catalog: &Catalog) -> String {
    let Some(schema) = parent_schema(error, catalog) else {
        return String::new();
    };
    let Some(properties) = schema["properties"].as_object() else {
        return String::new();
    };
    let required: Vec<&str> = schema["required"]
        .as_array()
        .map_or(vec![], |r| r.iter().filter_map(Value::as_str).collect());
    let names: Vec<String> = properties
        .keys()
        .map(|name| {
            if required.contains(&name.as_str()) {
                format!("{name} (required)")
            } else {
                name.clone()
            }
        })
        .collect();
    format!(". The properties allowed here are: {}", names.join(", "))
}

/// A JSON Pointer token: `~` and `/` are written out.
fn escape_token(name: &str) -> String {
    name.replace('~', "~0").replace('/', "~1")
}

/// A value as short text, at most 60 characters.
fn show(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() > 60 {
        format!("{}...", text.chars().take(57).collect::<String>())
    } else {
        text
    }
}

fn article(word: &str) -> String {
    if word.starts_with(['a', 'e', 'i', 'o', 'u']) {
        format!("an {word}")
    } else {
        format!("a {word}")
    }
}

fn kind_of(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Array(_) => "an array".to_string(),
        Value::Bool(_) => "a boolean".to_string(),
        Value::Number(_) => "a number".to_string(),
        Value::String(_) => "a string".to_string(),
        Value::Object(_) => "an object".to_string(),
    }
}
