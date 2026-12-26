//! What a person is shown when an agent's answer failed twice: the readable
//! words of the broken answer as one `Text` block, never empty, so nobody
//! sees a broken or blank canvas. A port of `salvage` in agent-canvas's
//! `kit/answer.js`.
//!
//! The order of an object's keys decides the order of the words. A
//! `serde_json::Value` keeps keys sorted, not as they were written, so the
//! raw text of the call gives the better result: use [`salvage_json`] where
//! the text is at hand.

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, json};

use super::MAX_STRING;
use super::flatten::flatten;
use super::js::{self, trim};
use super::text::text_form;

/// Shown when nothing at all can be read from a broken answer.
pub const EMPTY_FALLBACK: &str =
    "The agent tried to show an answer on the canvas, but it could not be read.";

/// Keys whose strings are labels for the drawer, not words for a person.
const NOT_WORDS: [&str; 9] = [
    "component",
    "tone",
    "status",
    "kind",
    "align",
    "format",
    "key",
    "id",
    "recommended",
];

/// A JSON value that keeps the order its object keys were written in.
enum Node {
    Null,
    Bool,
    Number(f64),
    String(String),
    Array(Vec<Node>),
    Object(Vec<(String, Node)>),
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NodeVisitor;
        impl<'de> Visitor<'de> for NodeVisitor {
            type Value = Node;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Node, E> {
                Ok(Node::Null)
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Node, E> {
                Ok(Node::Bool)
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Node, E> {
                Ok(Node::Number(v as f64))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Node, E> {
                Ok(Node::Number(v as f64))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Node, E> {
                Ok(Node::Number(v))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Node, E> {
                Ok(Node::String(v.to_string()))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Node, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element()? {
                    items.push(item);
                }
                Ok(Node::Array(items))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Node, A::Error> {
                let mut entries: Vec<(String, Node)> = Vec::new();
                while let Some((key, value)) = map.next_entry::<String, Node>()? {
                    // A key written twice keeps its first place and its last value, as in JavaScript.
                    match entries.iter_mut().find(|(known, _)| *known == key) {
                        Some((_, slot)) => *slot = value,
                        None => entries.push((key, value)),
                    }
                }
                Ok(Node::Object(entries))
            }
        }
        deserializer.deserialize_any(NodeVisitor)
    }
}

/// Text that looks like JSON: it starts, after white space, with `[` or `{`.
fn looks_like_json(text: &str) -> bool {
    text.trim_start_matches(js::is_space)
        .starts_with(['[', '{'])
}

/// The readable words of a broken answer, as Markdown for one `Text` block:
/// every string meant to be read, in order, a paragraph for each block. Never
/// empty, and never longer than a `Text` block may be.
pub fn salvage(input: &Value) -> String {
    salvage_json(&input.to_string())
}

/// Like [`salvage`], from the answer's JSON text, which keeps the order the
/// agent wrote its keys in. Text that is not JSON at all gives
/// [`EMPTY_FALLBACK`].
pub fn salvage_json(raw: &str) -> String {
    match serde_json::from_str::<Node>(raw) {
        Ok(input) => salvage_node(&input),
        Err(_) => EMPTY_FALLBACK.to_string(),
    }
}

fn salvage_node(input: &Node) -> String {
    let mut paragraphs: Vec<String> = Vec::new();
    let blocks = match input {
        Node::Object(entries) => entries
            .iter()
            .find(|(key, _)| key == "blocks")
            .map(|(_, v)| v),
        _ => None,
    };
    if let Some(Node::Array(blocks)) = blocks {
        for block in blocks {
            let mut words = Vec::new();
            gather(block, &mut words);
            if !words.is_empty() {
                paragraphs.push(sentences(&words));
            }
        }
    } else {
        // Not even the outer shape: take whatever strings there are.
        let mut words = Vec::new();
        gather(input, &mut words);
        if !words.is_empty() {
            paragraphs.push(sentences(&words));
        }
    }

    let text = paragraphs.join("\n\n");
    let text = trim(&text);
    if text.is_empty() {
        return EMPTY_FALLBACK.to_string();
    }
    // A Text block holds at most MAX_STRING characters, counted as the
    // schema counts them: whole characters, so an emoji is one. The cut keeps
    // one fewer and an ellipsis.
    if text.chars().count() > MAX_STRING {
        let kept: String = text.chars().take(MAX_STRING - 1).collect();
        return format!("{kept}…");
    }
    text.to_string()
}

/// Collects the words of a value into `into`.
fn gather(value: &Node, into: &mut Vec<String>) {
    match value {
        Node::String(text) => {
            if looks_like_json(text) {
                // Text that holds JSON, as small models often send a list: read inside it.
                match serde_json::from_str::<Node>(text) {
                    Ok(inner) => gather(&inner, into),
                    Err(_) => into.extend(strings_of_broken_json(text)),
                }
            } else if !trim(text).is_empty() {
                into.push(trim(text).to_string());
            }
        }
        Node::Number(n) => into.push(js::number_to_string(*n)),
        Node::Array(items) => items.iter().for_each(|item| gather(item, into)),
        Node::Object(entries) => {
            for (_, inner) in entries
                .iter()
                .filter(|(key, _)| !NOT_WORDS.contains(&key.as_str()))
            {
                gather(inner, into);
            }
        }
        Node::Null | Node::Bool => {}
    }
}

/// Strings run together as sentences: each one ends with a stop if it has no
/// punctuation of its own.
fn sentences(words: &[String]) -> String {
    words
        .iter()
        .map(|word| {
            if word.ends_with(['.', '?', '!', ':', ';']) {
                word.clone()
            } else {
                format!("{word}.")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A string literal that starts at `chars[at]` (a quote): where it ends,
/// after its closing quote. A backslash takes the character after it, which
/// may not be a line break (as `.` in the pattern `\\.` does not match one).
fn string_literal_end(chars: &[char], at: usize) -> Option<usize> {
    let mut i = at + 1;
    while i < chars.len() {
        match chars[i] {
            '"' => return Some(i + 1),
            '\\' => match chars.get(i + 1) {
                Some('\n' | '\r' | '\u{2028}' | '\u{2029}') | None => return None,
                Some(_) => i += 2,
            },
            _ => i += 1,
        }
    }
    None
}

/// The readable strings of text that looks like JSON but does not parse,
/// which is common when a small model closes its brackets in the wrong
/// order. It reads the string values in order and leaves out keys and the
/// labels the drawer uses, so the person reads words and not braces.
fn strings_of_broken_json(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut words = Vec::new();
    let mut last_key = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '"' {
            i += 1;
            continue;
        }
        let Some(end) = string_literal_end(&chars, i) else {
            i += 1;
            continue;
        };
        let literal: String = chars[i..end].iter().collect();
        // After the literal: white space, then a colon if it was a key.
        let mut next = end;
        while next < chars.len() && js::is_space(chars[next]) {
            next += 1;
        }
        let is_key = chars.get(next) == Some(&':');
        i = if is_key { next + 1 } else { next };
        // A literal that is not valid JSON (a raw line break inside it) is skipped.
        let Ok(Value::String(value)) = serde_json::from_str::<Value>(&literal) else {
            continue;
        };
        if is_key {
            last_key = value;
        } else if !NOT_WORDS.contains(&last_key.as_str()) && !trim(&value).is_empty() {
            words.push(trim(&value).to_string());
        }
    }
    words
}

/// What is kept for an answer that failed twice: the messages of a canvas
/// with the one `Text` block of its words, and that canvas's text form.
#[derive(Debug, Clone, PartialEq)]
pub struct Fallback {
    pub messages: Vec<Value>,
    pub text: String,
}

/// The fall-back canvas for an input, on `surface_id`. `words` is what
/// [`salvage`] or [`salvage_json`] made.
pub fn fallback(words: &str, surface_id: &str) -> Fallback {
    let show = json!({ "blocks": [{ "component": "Text", "text": words }] });
    let messages = flatten(&show, surface_id);
    let text = text_form(&messages);
    Fallback { messages, text }
}
