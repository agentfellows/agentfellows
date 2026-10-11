//! Policies: rules as data, and the check every tool call goes through.

use std::collections::{HashMap, HashSet};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Error, numbers, path};

/// One rule. Each has an `id` the application records when the rule denies
/// a call, the `tool` it applies to, and, where it reads one, the call's
/// `argument`. `message`, when given, is what the agent is told instead of
/// the rule's own reason.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
// The JSON form names the kind in a `kind` field: {"kind": "max_calls", ...}.
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Rule {
    /// The argument must not match `pattern`, a regular expression.
    DenyPattern {
        id: String,
        tool: String,
        argument: String,
        pattern: String,
        #[serde(default)]
        message: String,
    },
    /// The argument is at most `chars` characters.
    MaxLength {
        id: String,
        tool: String,
        argument: String,
        chars: usize,
        #[serde(default)]
        message: String,
    },
    /// The tool may be called at most `per_run` times in a run.
    MaxCalls {
        id: String,
        tool: String,
        per_run: usize,
        #[serde(default)]
        message: String,
    },
    /// The argument is required, and must be a value that an earlier call
    /// of one of the `from` tools returned, at `path` in its result. The
    /// object holding that value becomes the call's source.
    RequireSource {
        id: String,
        tool: String,
        argument: String,
        from: Vec<String>,
        path: String,
        #[serde(default)]
        message: String,
    },
    /// Every number in the argument must appear in the source that the
    /// `require_source` rule `source` found for this call. `fields`, when
    /// given, names the source's fields that state facts, such as `text`:
    /// only their numbers count, so the digits of an id or a hash in the
    /// same record do not.
    NumbersFromSource {
        id: String,
        tool: String,
        argument: String,
        source: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        fields: Vec<String>,
        #[serde(default)]
        message: String,
    },
}

impl Rule {
    pub fn id(&self) -> &str {
        match self {
            Rule::DenyPattern { id, .. }
            | Rule::MaxLength { id, .. }
            | Rule::MaxCalls { id, .. }
            | Rule::RequireSource { id, .. }
            | Rule::NumbersFromSource { id, .. } => id,
        }
    }

    pub fn tool(&self) -> &str {
        match self {
            Rule::DenyPattern { tool, .. }
            | Rule::MaxLength { tool, .. }
            | Rule::MaxCalls { tool, .. }
            | Rule::RequireSource { tool, .. }
            | Rule::NumbersFromSource { tool, .. } => tool,
        }
    }

    fn message(&self) -> &str {
        match self {
            Rule::DenyPattern { message, .. }
            | Rule::MaxLength { message, .. }
            | Rule::MaxCalls { message, .. }
            | Rule::RequireSource { message, .. }
            | Rule::NumbersFromSource { message, .. } => message,
        }
    }
}

/// A call a run has made, and what it returned. The application keeps a
/// run's calls, oldest first, and passes them to every check.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub tool: String,
    pub arguments: Value,
    /// `None` when the call failed or has not returned.
    pub result: Option<Value>,
}

/// What a call relies on: the value a `require_source` rule matched, and
/// the object in an earlier result that holds it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub rule: String,
    pub value: String,
    pub record: Value,
}

/// The answer to a check.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Verdict {
    /// The call may run. `sources` are what it relies on, for the
    /// application to keep with what the call produces.
    Allow { sources: Vec<Source> },
    /// The call may not run: `rule` is the rule's id, `reason` is for the
    /// agent, so it can correct the call.
    Deny { rule: String, reason: String },
}

/// A checked set of rules.
#[derive(Clone, Debug)]
pub struct Policy {
    rules: Vec<Rule>,
    // Each deny rule's pattern, compiled once.
    patterns: HashMap<String, Regex>,
}

impl Policy {
    /// Reads a policy from its JSON form: `{"rules": [...]}`.
    pub fn from_json(text: &str) -> Result<Policy, Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Form {
            rules: Vec<Rule>,
        }
        let form: Form = serde_json::from_str(text).map_err(|e| Error::Invalid(e.to_string()))?;
        Policy::new(form.rules)
    }

    /// Checks that the rules fit together: unique ids, patterns that
    /// compile, paths of the right shape, and each `numbers_from_source`
    /// naming a `require_source` rule on the same tool and argument's call.
    pub fn new(rules: Vec<Rule>) -> Result<Policy, Error> {
        let mut ids = HashSet::new();
        let mut patterns = HashMap::new();
        for rule in &rules {
            if rule.id().is_empty() || rule.tool().is_empty() {
                return Err(Error::Invalid("every rule needs an id and a tool".into()));
            }
            if !ids.insert(rule.id().to_string()) {
                return Err(Error::Invalid(format!("two rules are named {}", rule.id())));
            }
            match rule {
                Rule::DenyPattern { id, pattern, .. } => {
                    let re = Regex::new(pattern).map_err(|e| {
                        Error::Invalid(format!("{id}: the pattern does not compile: {e}"))
                    })?;
                    patterns.insert(id.clone(), re);
                }
                Rule::RequireSource { id, from, path, .. } => {
                    if from.is_empty() {
                        return Err(Error::Invalid(format!(
                            "{id}: name the tools a source comes from"
                        )));
                    }
                    if !path::valid(path) {
                        return Err(Error::Invalid(format!(
                            "{id}: {path:?} is not a path such as posts[].url"
                        )));
                    }
                }
                Rule::MaxCalls { id, per_run, .. } if *per_run == 0 => {
                    return Err(Error::Invalid(format!(
                        "{id}: per_run of 0 would forbid the tool; leave the tool out instead"
                    )));
                }
                _ => {}
            }
        }
        for rule in &rules {
            if let Rule::NumbersFromSource {
                id, tool, source, ..
            } = rule
            {
                let fits = rules.iter().any(|r| {
                    matches!(r, Rule::RequireSource { id: sid, tool: stool, .. } if sid == source && stool == tool)
                });
                if !fits {
                    return Err(Error::Invalid(format!(
                        "{id}: {source} is not a require_source rule on {tool}"
                    )));
                }
            }
        }
        Ok(Policy { rules, patterns })
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// Decides whether a call of `tool` with `arguments` may run, given the
    /// calls the run has already made. Rules are checked in the order the
    /// policy lists them; the first that refuses decides.
    pub fn check(&self, history: &[Call], tool: &str, arguments: &Value) -> Verdict {
        let mut sources: Vec<Source> = Vec::new();
        // Source rules run first, so a numbers rule listed before its
        // source rule still finds the source.
        let ordered = self
            .rules
            .iter()
            .filter(|r| r.tool() == tool)
            .filter(|r| matches!(r, Rule::RequireSource { .. }))
            .chain(
                self.rules
                    .iter()
                    .filter(|r| r.tool() == tool)
                    .filter(|r| !matches!(r, Rule::RequireSource { .. })),
            );
        for rule in ordered {
            if let Err(reason) = self.one(rule, history, arguments, &mut sources) {
                let reason = if rule.message().is_empty() {
                    reason
                } else {
                    rule.message().to_string()
                };
                return Verdict::Deny {
                    rule: rule.id().to_string(),
                    reason,
                };
            }
        }
        Verdict::Allow { sources }
    }

    fn one(
        &self,
        rule: &Rule,
        history: &[Call],
        arguments: &Value,
        sources: &mut Vec<Source>,
    ) -> Result<(), String> {
        match rule {
            Rule::DenyPattern { id, argument, .. } => {
                let text = text_of(arguments, argument);
                match self.patterns[id].find(&text) {
                    Some(m) => Err(format!("{argument} may not contain {:?}", m.as_str())),
                    None => Ok(()),
                }
            }
            Rule::MaxLength {
                argument, chars, ..
            } => {
                let n = text_of(arguments, argument).chars().count();
                if n > *chars {
                    Err(format!("{argument} is {n} characters; the most is {chars}"))
                } else {
                    Ok(())
                }
            }
            Rule::MaxCalls { tool, per_run, .. } => {
                let made = history.iter().filter(|c| c.tool == *tool).count();
                if made >= *per_run {
                    Err(format!(
                        "this run has called {tool} {made} times, its limit; work with what you have"
                    ))
                } else {
                    Ok(())
                }
            }
            Rule::RequireSource {
                id,
                argument,
                from,
                path,
                ..
            } => {
                let value = text_of(arguments, argument);
                if value.trim().is_empty() {
                    return Err(format!(
                        "{argument} is required: a value returned by {} in this run",
                        from.join(" or ")
                    ));
                }
                let found = history
                    .iter()
                    .filter(|c| from.contains(&c.tool))
                    .filter_map(|c| c.result.as_ref())
                    .flat_map(|r| path::select(r, path))
                    .find(|(_, v)| v.as_str() == Some(value.trim()));
                match found {
                    Some((record, _)) => {
                        sources.push(Source {
                            rule: id.clone(),
                            value: value.trim().to_string(),
                            record: record.clone(),
                        });
                        Ok(())
                    }
                    None => Err(format!(
                        "{argument} must be a value {} returned in this run; {value:?} is not one",
                        from.join(" or ")
                    )),
                }
            }
            Rule::NumbersFromSource {
                argument,
                source,
                fields,
                ..
            } => {
                // The source rule ran first; if it found nothing it denied.
                let Some(found) = sources.iter().find(|s| s.rule == *source) else {
                    return Ok(());
                };
                let known = if fields.is_empty() {
                    numbers::in_value(&found.record)
                } else {
                    fields
                        .iter()
                        .filter_map(|f| found.record.get(f))
                        .flat_map(numbers::in_value)
                        .collect()
                };
                let mut unknown: Vec<String> = numbers::in_text(&text_of(arguments, argument))
                    .into_iter()
                    .filter(|n| !known.contains(n))
                    .collect();
                unknown.sort();
                if unknown.is_empty() {
                    Ok(())
                } else {
                    Err(format!(
                        "{argument} states {} that the source does not; use only numbers the source states",
                        unknown.join(", ")
                    ))
                }
            }
        }
    }
}

/// An argument as text: a string as it is, anything else as JSON, and a
/// missing argument as empty.
fn text_of(arguments: &Value, name: &str) -> String {
    match arguments.get(name) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}
