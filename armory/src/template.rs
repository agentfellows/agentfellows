//! Templates fill values; they do not compute.
//!
//! `{{input.number}}`, `{{setting.repo.owner}}`, `{{page.cursor}}` and, in
//! an answer, `{{answer.id}}` name a value; `| default(20)` gives one when
//! it is absent, and `| map(completed=closed, *=open)` looks it up in a
//! table the manifest writes out, and `| email` turns a whole input
//! object into the message Gmail's API sends. `{{input}}` alone is the
//! whole input. There are no loops, conditions or
//! functions: a manifest that could compute could also leak.
//!
//! A string that is one template whole keeps the value's type, and an
//! absent value drops the field it fills. A template inside longer text is
//! text, and an absent one is an error. Only `{{` opens a template, so a
//! GraphQL query's braces are text.

use std::collections::BTreeMap;
use std::fmt;

use serde_json::{Map, Value};

use crate::email;

/// What a template names.
#[derive(Clone, Debug, PartialEq)]
pub enum Reference {
    Input(Vec<String>),
    Setting { name: String, part: Option<String> },
    PageCursor,
    Answer(Vec<String>),
}

impl fmt::Display for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reference::Input(path) if path.is_empty() => f.write_str("input"),
            Reference::Input(path) => write!(f, "input.{}", path.join(".")),
            Reference::Setting { name, part: None } => write!(f, "setting.{name}"),
            Reference::Setting {
                name,
                part: Some(p),
            } => write!(f, "setting.{name}.{p}"),
            Reference::PageCursor => f.write_str("page.cursor"),
            Reference::Answer(path) if path.is_empty() => f.write_str("answer"),
            Reference::Answer(path) => write!(f, "answer.{}", path.join(".")),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Filter {
    Default(Value),
    /// The table, and what an unlisted or absent value becomes.
    Map(BTreeMap<String, Value>, Option<Value>),
    /// An object with `to`, `subject` and `text` made into an RFC 5322
    /// message, base64url, for Gmail's `messages.send`.
    Email,
}

#[derive(Clone, Debug, PartialEq)]
struct Expression {
    reference: Reference,
    filter: Option<Filter>,
}

#[derive(Clone, Debug, PartialEq)]
enum Piece {
    Text(String),
    Value(Expression),
}

/// A string read as text and templates.
#[derive(Clone, Debug, PartialEq)]
pub struct Template(Vec<Piece>);

impl Template {
    pub fn references(&self) -> impl Iterator<Item = &Reference> {
        self.0.iter().filter_map(|p| match p {
            Piece::Value(e) => Some(&e.reference),
            Piece::Text(_) => None,
        })
    }
}

/// Reads `text` into its pieces.
pub fn parse(text: &str) -> Result<Template, String> {
    let mut pieces = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        if start > 0 {
            pieces.push(Piece::Text(rest[..start].to_string()));
        }
        let after = &rest[start + 2..];
        let end = after
            .find("}}")
            .ok_or_else(|| format!("a template in {text:?} is not closed"))?;
        pieces.push(Piece::Value(expression(after[..end].trim())?));
        rest = &after[end + 2..];
    }
    if !rest.is_empty() {
        pieces.push(Piece::Text(rest.to_string()));
    }
    Ok(Template(pieces))
}

fn expression(text: &str) -> Result<Expression, String> {
    let (reference, filter) = match text.split_once('|') {
        Some((r, f)) => (r.trim(), Some(filter(f.trim())?)),
        None => (text, None),
    };
    Ok(Expression {
        reference: reference_of(reference)?,
        filter,
    })
}

fn reference_of(text: &str) -> Result<Reference, String> {
    let mut parts = text.split('.').map(str::to_string);
    let root = parts.next().unwrap_or_default();
    let rest: Vec<String> = parts.collect();
    // `{{answer}}` is the service's whole answer, such as a document's text;
    // `{{input}}` is the whole input, which `| email` reads.
    if root == "answer" && rest.is_empty() {
        return Ok(Reference::Answer(rest));
    }
    if root == "input" && rest.is_empty() {
        return Ok(Reference::Input(rest));
    }
    if rest.is_empty() || rest.iter().any(String::is_empty) {
        return Err(format!("{{{{{text}}}}} names nothing"));
    }
    match root.as_str() {
        "input" => Ok(Reference::Input(rest)),
        "answer" => Ok(Reference::Answer(rest)),
        "page" if rest == ["cursor"] => Ok(Reference::PageCursor),
        "setting" if rest.len() <= 2 => Ok(Reference::Setting {
            name: rest[0].clone(),
            part: rest.get(1).cloned(),
        }),
        _ => Err(format!(
            "{{{{{text}}}}} is not input, setting, page.cursor or answer"
        )),
    }
}

fn filter(text: &str) -> Result<Filter, String> {
    let args = |name: &str| {
        text.strip_prefix(name)
            .and_then(|r| r.strip_prefix('('))
            .and_then(|r| r.strip_suffix(')'))
    };
    if text == "email" {
        return Ok(Filter::Email);
    }
    if let Some(arg) = args("default") {
        return Ok(Filter::Default(literal(arg.trim())));
    }
    if let Some(arg) = args("map") {
        let mut table = BTreeMap::new();
        let mut otherwise = None;
        for pair in arg.split(',') {
            let (k, v) = pair
                .split_once('=')
                .ok_or_else(|| format!("map's {pair:?} is key=value"))?;
            let (k, v) = (k.trim(), literal(v.trim()));
            if k == "*" {
                otherwise = Some(v);
            } else {
                table.insert(k.to_string(), v);
            }
        }
        return Ok(Filter::Map(table, otherwise));
    }
    Err(format!("{text:?} is not default(...), map(...) or email"))
}

/// A literal: JSON when it reads as JSON (20, true, null), text otherwise.
fn literal(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string()))
}

/// The values templates are filled from.
#[derive(Clone, Copy, Debug)]
pub struct Context<'a> {
    pub input: &'a Value,
    /// Settings by name, and each part as `name.part`.
    pub settings: &'a BTreeMap<String, String>,
    pub cursor: Option<&'a Value>,
    pub answer: Option<&'a Value>,
}

impl Context<'_> {
    fn lookup(&self, r: &Reference) -> Option<Value> {
        let walk = |root: &Value, path: &[String]| -> Option<Value> {
            let mut at = root;
            for step in path {
                at = match at {
                    Value::Object(o) => o.get(step)?,
                    Value::Array(a) => a.get(step.parse::<usize>().ok()?)?,
                    _ => return None,
                };
            }
            (!at.is_null()).then(|| at.clone())
        };
        match r {
            Reference::Input(path) => walk(self.input, path),
            Reference::Answer(path) => walk(self.answer?, path),
            Reference::PageCursor => self.cursor.filter(|c| !c.is_null()).cloned(),
            Reference::Setting { name, part } => {
                let key = match part {
                    Some(p) => format!("{name}.{p}"),
                    None => name.clone(),
                };
                self.settings.get(&key).cloned().map(Value::String)
            }
        }
    }

    fn evaluate(&self, e: &Expression) -> Result<Option<Value>, String> {
        let found = self.lookup(&e.reference);
        Ok(match &e.filter {
            None => found,
            Some(Filter::Default(d)) => found.or_else(|| Some(d.clone())),
            Some(Filter::Map(table, otherwise)) => {
                let key = found.map(|v| match v {
                    Value::String(s) => s,
                    other => other.to_string(),
                });
                key.and_then(|k| table.get(&k).cloned())
                    .or_else(|| otherwise.clone())
            }
            Some(Filter::Email) => match found {
                Some(message) => Some(Value::String(email::raw(&message)?)),
                None => None,
            },
        })
    }
}

/// Fills one string: `None` when it is one template whole whose value is
/// absent.
pub fn fill_str(text: &str, cx: &Context) -> Result<Option<Value>, String> {
    let t = parse(text)?;
    if let [Piece::Value(e)] = t.0.as_slice() {
        return cx.evaluate(e);
    }
    fill_text(&t, cx).map(|s| Some(Value::String(s)))
}

/// Fills a template as text: every value must be present and plain.
pub fn fill_text(t: &Template, cx: &Context) -> Result<String, String> {
    let mut out = String::new();
    for piece in &t.0 {
        match piece {
            Piece::Text(s) => out.push_str(s),
            Piece::Value(e) => match cx.evaluate(e)? {
                None => return Err(format!("{} is needed", e.reference)),
                Some(Value::String(s)) => out.push_str(&s),
                Some(v @ (Value::Number(_) | Value::Bool(_))) => out.push_str(&v.to_string()),
                Some(_) => return Err(format!("{} is not text", e.reference)),
            },
        }
    }
    Ok(out)
}

/// Fills every string in a JSON template; a field whose value is absent is
/// left out.
pub fn fill_json(v: &Value, cx: &Context) -> Result<Value, String> {
    Ok(match v {
        Value::String(s) => fill_str(s, cx)?.unwrap_or(Value::Null),
        Value::Array(a) => Value::Array(
            a.iter()
                .map(|x| fill_json(x, cx))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(o) => {
            let mut out = Map::new();
            for (k, x) in o {
                let filled = match x {
                    Value::String(s) => fill_str(s, cx)?,
                    other => Some(fill_json(other, cx)?),
                };
                if let Some(f) = filled {
                    out.insert(k.clone(), f);
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cx<'a>(input: &'a Value, settings: &'a BTreeMap<String, String>) -> Context<'a> {
        Context {
            input,
            settings,
            cursor: None,
            answer: None,
        }
    }

    #[test]
    fn a_whole_template_keeps_its_type_and_an_absent_one_drops_its_field() {
        let input = json!({ "number": 7, "title": "Fix" });
        let settings = BTreeMap::new();
        let filled = fill_json(
            &json!({ "n": "{{input.number}}", "t": "{{input.title}}", "gone": "{{input.body}}",
                     "limit": "{{input.limit | default(20)}}" }),
            &cx(&input, &settings),
        )
        .unwrap();
        assert_eq!(filled, json!({ "n": 7, "t": "Fix", "limit": 20 }));
    }

    #[test]
    fn a_table_looks_a_value_up_and_says_what_anything_else_becomes() {
        let settings = BTreeMap::new();
        let t = "{{input.why | map(completed=closed, not_planned=closed, *=open)}}";
        for (input, state) in [
            (json!({ "why": "completed" }), "closed"),
            (json!({ "why": "not_planned" }), "closed"),
            (json!({}), "open"),
        ] {
            assert_eq!(
                fill_str(t, &cx(&input, &settings)).unwrap(),
                Some(json!(state))
            );
        }
    }

    #[test]
    fn text_with_a_template_in_it_needs_every_value() {
        let input = json!({ "q": "rust" });
        let settings = BTreeMap::from([("repo.owner".to_string(), "desk".to_string())]);
        let c = cx(&input, &settings);
        assert_eq!(
            fill_str("{{setting.repo.owner}} on {{input.q}}", &c).unwrap(),
            Some(json!("desk on rust"))
        );
        let missing = fill_str("about {{input.missing}}", &c).unwrap_err();
        assert!(missing.contains("input.missing is needed"), "{missing}");
    }

    #[test]
    fn a_template_names_only_what_it_may() {
        for bad in [
            "{{secret.token}}",
            "{{env.HOME}}",
            "{{input | email | email}}",
            "{{setting}}",
            "{{input.a | upper}}",
            "{{input.a",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
