//! Policies: rules as data, and the check every tool call goes through.

use std::collections::{HashMap, HashSet};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Error, command, numbers, path};

/// One rule. Each has an `id` the application records when the rule denies
/// a call, the `tool` it applies to, and, where it reads one, the call's
/// `argument`. `message`, when given, is what the agent is told instead of
/// the rule's own reason. `stop_after`, when given, makes the rule's nth
/// refusal in a run ask the application to stop the run (ADR 0003).
///
/// `max_calls` and `max_repeats` may name the tool `*`, for every tool, and
/// then list in `except` the tools they leave out.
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_after: Option<usize>,
    },
    /// The argument is at most `chars` characters.
    MaxLength {
        id: String,
        tool: String,
        argument: String,
        chars: usize,
        #[serde(default)]
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_after: Option<usize>,
    },
    /// The tool may be called at most `per_run` times in a run; with the
    /// tool `*`, all tools together.
    MaxCalls {
        id: String,
        tool: String,
        per_run: usize,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        except: Vec<String>,
        #[serde(default)]
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_after: Option<usize>,
    },
    /// The same tool with the same arguments, getting the same answer, may
    /// be called at most `times` times in a row in a run: an agent asking
    /// again and learning nothing new is caught in a loop. A call whose
    /// answer changed, such as a list read again after an update, is not a
    /// repeat. `except` leaves out tools on `*` whose repeat is always fair.
    MaxRepeats {
        id: String,
        tool: String,
        times: usize,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        except: Vec<String>,
        #[serde(default)]
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_after: Option<usize>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_after: Option<usize>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_after: Option<usize>,
    },
    /// A command it matches runs (ADR 0004).
    AllowCommand(CommandRule),
    /// A command it matches is refused.
    RefuseCommand(CommandRule),
    /// A command it matches waits for a person.
    WaitCommand(CommandRule),
    /// A command it matches is left to a judge the application asks.
    JudgeCommand(CommandRule),
}

/// What a command rule matches, in a command line given to the shell tool
/// `tool` (ADR 0004). A rule matches a simple command when its program is
/// one of `programs`, patterns where `*` stands for any text such as `*.py`;
/// when `subcommands` is given, its first argument that is not a flag is one
/// of them, as `push` in `git push`; and when `args` is given, one of its
/// arguments matches one of those patterns, as `-rf` matches `-*r*`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandRule {
    pub id: String,
    pub tool: String,
    pub programs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subcommands: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default)]
    pub message: String,
}

impl CommandRule {
    fn matches(&self, simple: &command::Simple) -> bool {
        let program = simple.program();
        self.programs.iter().any(|p| command::glob(p, program))
            && (self.subcommands.is_empty()
                || simple
                    .subcommand()
                    .is_some_and(|sub| self.subcommands.iter().any(|s| s == sub)))
            && (self.args.is_empty()
                || simple
                    .args()
                    .iter()
                    .any(|a| self.args.iter().any(|p| command::glob(p, a))))
    }
}

/// What may happen to a command line (ADR 0004). From the least strict to
/// the most: run, judge, undecided, wait, refuse.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum CommandVerdict {
    /// Every command in the line is allowed.
    Run,
    /// The rule `rule` leaves `command` to a judge; nothing stricter matched.
    Judge { rule: String, command: String },
    /// No rule decides, or the text does not say what runs: a person decides.
    Undecided { reason: String },
    /// The rule `rule` makes the line wait for a person.
    Wait { rule: String, reason: String },
    /// The rule `rule` refuses the line; `reason` is for the agent.
    Refuse { rule: String, reason: String },
}

impl CommandVerdict {
    /// How strict it is, for keeping the strictest of a line's commands.
    fn strictness(&self) -> u8 {
        match self {
            CommandVerdict::Run => 0,
            CommandVerdict::Judge { .. } => 1,
            CommandVerdict::Undecided { .. } => 2,
            CommandVerdict::Wait { .. } => 3,
            CommandVerdict::Refuse { .. } => 4,
        }
    }
}

impl Rule {
    /// The command rule inside, for the four command kinds.
    fn command(&self) -> Option<&CommandRule> {
        match self {
            Rule::AllowCommand(c)
            | Rule::RefuseCommand(c)
            | Rule::WaitCommand(c)
            | Rule::JudgeCommand(c) => Some(c),
            _ => None,
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Rule::DenyPattern { id, .. }
            | Rule::MaxLength { id, .. }
            | Rule::MaxCalls { id, .. }
            | Rule::MaxRepeats { id, .. }
            | Rule::RequireSource { id, .. }
            | Rule::NumbersFromSource { id, .. } => id,
            Rule::AllowCommand(c)
            | Rule::RefuseCommand(c)
            | Rule::WaitCommand(c)
            | Rule::JudgeCommand(c) => &c.id,
        }
    }

    pub fn tool(&self) -> &str {
        match self {
            Rule::DenyPattern { tool, .. }
            | Rule::MaxLength { tool, .. }
            | Rule::MaxCalls { tool, .. }
            | Rule::MaxRepeats { tool, .. }
            | Rule::RequireSource { tool, .. }
            | Rule::NumbersFromSource { tool, .. } => tool,
            Rule::AllowCommand(c)
            | Rule::RefuseCommand(c)
            | Rule::WaitCommand(c)
            | Rule::JudgeCommand(c) => &c.tool,
        }
    }

    fn message(&self) -> &str {
        match self {
            Rule::DenyPattern { message, .. }
            | Rule::MaxLength { message, .. }
            | Rule::MaxCalls { message, .. }
            | Rule::MaxRepeats { message, .. }
            | Rule::RequireSource { message, .. }
            | Rule::NumbersFromSource { message, .. } => message,
            Rule::AllowCommand(c)
            | Rule::RefuseCommand(c)
            | Rule::WaitCommand(c)
            | Rule::JudgeCommand(c) => &c.message,
        }
    }

    /// After how many refusals in a run the rule asks to stop the run.
    pub fn stop_after(&self) -> Option<usize> {
        match self {
            Rule::DenyPattern { stop_after, .. }
            | Rule::MaxLength { stop_after, .. }
            | Rule::MaxCalls { stop_after, .. }
            | Rule::MaxRepeats { stop_after, .. }
            | Rule::RequireSource { stop_after, .. }
            | Rule::NumbersFromSource { stop_after, .. } => *stop_after,
            // A command rule decides a command line, not a call: see
            // `Policy::decide_command`.
            Rule::AllowCommand(_)
            | Rule::RefuseCommand(_)
            | Rule::WaitCommand(_)
            | Rule::JudgeCommand(_) => None,
        }
    }

    /// Tools a rule on `*` leaves out.
    fn except(&self) -> &[String] {
        match self {
            Rule::MaxCalls { except, .. } | Rule::MaxRepeats { except, .. } => except,
            _ => &[],
        }
    }

    /// Whether the rule applies to a call of `tool`.
    fn covers(&self, tool: &str) -> bool {
        self.tool() == tool || (self.tool() == "*" && !self.except().iter().any(|t| t == tool))
    }
}

/// A call a run has made or tried, and what it returned. The application
/// keeps a run's calls, oldest first, and passes them to every check. It
/// keeps refused attempts too, with the rule that refused them: rules count
/// only the calls that ran, and `stop_after` counts refusals (ADR 0003).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub tool: String,
    pub arguments: Value,
    /// `None` when the call failed, was refused or has not returned.
    pub result: Option<Value>,
    /// The id of the rule that refused it; `None` when it ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused_by: Option<String>,
}

impl Call {
    /// A call that ran, and what it returned.
    pub fn ran(tool: &str, arguments: Value, result: Option<Value>) -> Call {
        Call {
            tool: tool.to_string(),
            arguments,
            result,
            refused_by: None,
        }
    }

    /// An attempt that `rule` refused.
    pub fn refused(tool: &str, arguments: Value, rule: &str) -> Call {
        Call {
            tool: tool.to_string(),
            arguments,
            result: None,
            refused_by: Some(rule.to_string()),
        }
    }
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
    /// agent, so it can correct the call. `stop` asks the application to
    /// stop the run: the rule has refused `stop_after` times.
    Deny {
        rule: String,
        reason: String,
        #[serde(default)]
        stop: bool,
    },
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
                Rule::AllowCommand(c)
                | Rule::RefuseCommand(c)
                | Rule::WaitCommand(c)
                | Rule::JudgeCommand(c) => {
                    let patterns = c.programs.iter().chain(&c.subcommands).chain(&c.args);
                    if c.programs.is_empty() || patterns.clone().any(|p| p.is_empty()) {
                        return Err(Error::Invalid(format!(
                            "{}: name the programs it matches, and no empty pattern",
                            c.id
                        )));
                    }
                }
                Rule::MaxCalls { id, per_run, .. } if *per_run == 0 => {
                    return Err(Error::Invalid(format!(
                        "{id}: per_run of 0 would forbid the tool; leave the tool out instead"
                    )));
                }
                Rule::MaxRepeats { id, times, .. } if *times == 0 => {
                    return Err(Error::Invalid(format!(
                        "{id}: times of 0 would forbid the tool; leave the tool out instead"
                    )));
                }
                _ => {}
            }
            if rule.tool() == "*"
                && !matches!(rule, Rule::MaxCalls { .. } | Rule::MaxRepeats { .. })
            {
                return Err(Error::Invalid(format!(
                    "{}: only max_calls and max_repeats may name the tool *",
                    rule.id()
                )));
            }
            if !rule.except().is_empty() && rule.tool() != "*" {
                return Err(Error::Invalid(format!(
                    "{}: except lists tools left out of a rule on *",
                    rule.id()
                )));
            }
            if rule.stop_after() == Some(0) {
                return Err(Error::Invalid(format!(
                    "{}: stop_after counts refusals, from 1",
                    rule.id()
                )));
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

    /// The command rules agent-guard suggests for a shell tool named
    /// `shell` (ADR 0004), in `default-commands.json`: reading and building
    /// in the working folder run; running a script is left to a judge;
    /// deleting recursively or outside the working folder, pushing,
    /// installing and sending data with `curl` or `wget` wait for a person.
    /// An application puts them after its own rules, which then come first.
    pub fn default_command_rules() -> Vec<Rule> {
        // `include_str!` reads the file into the program when it is built.
        let text = include_str!("default-commands.json");
        Policy::from_json(text)
            .expect("the default command rules are a valid policy")
            .rules
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// Decides whether a call of `tool` with `arguments` may run, given the
    /// calls the run has already made or tried. Rules are checked in the
    /// order the policy lists them; the first that refuses decides.
    pub fn check(&self, history: &[Call], tool: &str, arguments: &Value) -> Verdict {
        let mut sources: Vec<Source> = Vec::new();
        // Source rules run first, so a numbers rule listed before its
        // source rule still finds the source.
        let ordered = self
            .rules
            .iter()
            .filter(|r| r.covers(tool) && r.command().is_none())
            .filter(|r| matches!(r, Rule::RequireSource { .. }))
            .chain(
                self.rules
                    .iter()
                    .filter(|r| r.covers(tool) && r.command().is_none())
                    .filter(|r| !matches!(r, Rule::RequireSource { .. })),
            );
        for rule in ordered {
            if let Err(reason) = self.one(rule, history, tool, arguments, &mut sources) {
                let reason = if rule.message().is_empty() {
                    reason
                } else {
                    rule.message().to_string()
                };
                // This refusal, and those before it in the run.
                let refusals = 1 + history
                    .iter()
                    .filter(|c| c.refused_by.as_deref() == Some(rule.id()))
                    .count();
                return Verdict::Deny {
                    rule: rule.id().to_string(),
                    reason,
                    stop: rule.stop_after().is_some_and(|n| refusals >= n),
                };
            }
        }
        Verdict::Allow { sources }
    }

    /// Decides a command line given to the shell tool `tool`, by the
    /// command rules on it (ADR 0004). Each simple command in the line is
    /// decided by the first rule that matches it, in the policy's order, and
    /// is undecided when none does; the line takes the strictest of its
    /// commands' decisions. A line whose text does not say what runs, such
    /// as one that expands a value or gives a shell a string, is undecided.
    /// `check` still applies the call rules, such as `max_calls`, to the
    /// same call.
    pub fn decide_command(&self, tool: &str, line: &str) -> CommandVerdict {
        let commands = match command::split(line) {
            Ok(commands) => commands,
            Err(why) => {
                return CommandVerdict::Undecided {
                    reason: format!("{why}, so a person decides"),
                };
            }
        };
        let rules: Vec<&Rule> = self
            .rules
            .iter()
            .filter(|r| r.command().is_some_and(|c| c.tool == tool))
            .collect();
        let mut verdict = CommandVerdict::Run;
        for simple in &commands {
            let text = simple.text();
            let matched = rules
                .iter()
                .find(|r| r.command().is_some_and(|c| c.matches(simple)));
            let this = match matched {
                None => CommandVerdict::Undecided {
                    reason: format!("no rule decides {text}, so a person decides"),
                },
                Some(rule) => {
                    let id = rule.id().to_string();
                    let said = |own: String| {
                        if rule.message().is_empty() {
                            own
                        } else {
                            rule.message().to_string()
                        }
                    };
                    match rule {
                        Rule::AllowCommand(_) => CommandVerdict::Run,
                        Rule::JudgeCommand(_) => CommandVerdict::Judge {
                            rule: id,
                            command: text,
                        },
                        Rule::WaitCommand(_) => CommandVerdict::Wait {
                            reason: said(format!("{text} waits for a person ({id})")),
                            rule: id,
                        },
                        Rule::RefuseCommand(_) => CommandVerdict::Refuse {
                            reason: said(format!("{text} may not run ({id})")),
                            rule: id,
                        },
                        _ => unreachable!("only command rules are matched"),
                    }
                }
            };
            if this.strictness() > verdict.strictness() {
                verdict = this;
            }
        }
        verdict
    }

    fn one(
        &self,
        rule: &Rule,
        history: &[Call],
        called: &str,
        arguments: &Value,
        sources: &mut Vec<Source>,
    ) -> Result<(), String> {
        // Only calls that ran count towards limits and sources.
        let ran = || history.iter().filter(|c| c.refused_by.is_none());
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
                let made = ran()
                    .filter(|c| {
                        (tool == "*" && !rule.except().contains(&c.tool)) || c.tool == *tool
                    })
                    .count();
                if made < *per_run {
                    Ok(())
                } else if tool == "*" {
                    Err(format!(
                        "this run has made {made} tool calls, its limit; finish with what you have"
                    ))
                } else {
                    Err(format!(
                        "this run has called {tool} {made} times, its limit; work with what you have"
                    ))
                }
            }
            Rule::MaxRepeats { times, .. } => {
                let same: Vec<&Call> = ran()
                    .filter(|c| c.tool == called && c.arguments == *arguments)
                    .collect();
                // The last `times` of them, if they all got the same answer.
                let looping = same.len() >= *times
                    && same[same.len() - times..]
                        .windows(2)
                        .all(|w| w[0].result == w[1].result);
                if looping {
                    Err(format!(
                        "this run has called {called} with these arguments {times} times and got the same answer; repeating it will not change the answer, so try something else"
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
                let found = ran()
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
            // Command rules are left out of `check` before this.
            Rule::AllowCommand(_)
            | Rule::RefuseCommand(_)
            | Rule::WaitCommand(_)
            | Rule::JudgeCommand(_) => Ok(()),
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
