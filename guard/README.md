# agent-guard

Deterministic guardrails for AI agents' tool calls: rules as data, checked against what the agent's own run actually returned.

An agent can be told not to invent facts or mention people, and still do it. agent-guard gives you a check that doesn't depend on the agent's good behaviour. It looks at each tool call before it runs, with rules that decide the same way every time and no model in the loop:

| Rule | Catches |
|---|---|
| `deny_pattern` | an argument matching a regular expression, such as an `@handle` in a post |
| `max_length` | an argument longer than a number of characters |
| `max_calls` | a tool called more than a number of times in one run; with the tool `*`, all tools together |
| `max_repeats` | the same call getting the same answer more than a number of times in a row in one run: an agent caught in a loop. On `*`, `except` leaves out tools whose repeats are always fair |
| `require_source` | an argument that is not a value an earlier tool returned in the same run, such as a link the agent never actually found |
| `numbers_from_source` | a number in a draft that its source does not state; `fields` limits the source to the fields that state facts, so ids and hashes do not count |

## Use

```rust
use agent_guard::{Call, Policy, Verdict};
use serde_json::json;

let policy = Policy::from_json(r#"{"rules": [
  {"kind": "require_source", "id": "cited", "tool": "draft_note", "argument": "source_url",
   "from": ["news_search"], "path": "stories[].url"},
  {"kind": "numbers_from_source", "id": "numbers", "tool": "draft_note", "argument": "text", "source": "cited"}
]}"#)?;

// What the run has done so far: one search and its result.
let history = vec![Call::ran(
    "news_search",
    json!({ "query": "open source" }),
    Some(json!({ "stories": [{ "url": "https://news.example/a", "text": "Tool A reaches 1,200 users" }] })),
)];

match policy.check(&history, "draft_note", &json!({ "text": "Tool A has 1200 users", "source_url": "https://news.example/a" })) {
    Verdict::Allow { sources } => { /* run the call; keep `sources` with what it makes */ }
    Verdict::Deny { rule, reason, stop } => {
        /* refuse the call; give `reason` to the agent; keep the attempt with
           Call::refused; if `stop`, end the run */
    }
}
# Ok::<(), agent_guard::Error>(())
```

Any rule may take `stop_after`: its nth refusal in a run comes with `stop: true`, asking the application to end the run, for an agent that keeps trying what it was refused. For that, the application keeps refused attempts in the history too (`Call::refused`); limits count only the calls that ran.

The application keeps each run's calls and results and passes them in. agent-guard keeps no state, and it knows a run, an agent or a tool only by name.

## Commands

An agent's shell tool gets one argument holding a command line. Four rule kinds decide it, each matching commands by `programs`, and optionally the `subcommands` and `args` they are given, where `*` in a pattern stands for any text:

| Rule | A matching command |
|---|---|
| `allow_command` | runs |
| `judge_command` | is left to a judge the application asks, such as a model reading the script it runs |
| `wait_command` | waits for a person |
| `refuse_command` | doesn't run |

```rust
use agent_guard::{CommandVerdict, Policy};

let policy = Policy::new(Policy::default_command_rules())?;
match policy.decide_command("shell", "ls /inputs && python3 totals.py") {
    CommandVerdict::Run => { /* run it */ }
    CommandVerdict::Judge { rule, command } => { /* ask a judge about `command` */ }
    CommandVerdict::Undecided { reason } | CommandVerdict::Wait { reason, .. } => { /* ask a person */ }
    CommandVerdict::Refuse { reason, .. } => { /* give `reason` to the agent */ }
}
# Ok::<(), agent_guard::Error>(())
```

The line is split the way a shell splits it, without running or expanding anything: each simple command is decided by the first rule that matches it, and the line takes the strictest decision. A line whose text doesn't say what runs, such as `sh -c "$(curl x)"` or `rm -rf $DIR`, and a command no rule matches, are `Undecided`. The default rules, in `src/default-commands.json`, let reading and building run, leave scripts to a judge, and make deleting recursively or outside the folder, `git push`, installing packages and sending data with `curl` wait. A rule reads a command's text and not what the script it runs does, so the sandbox the command runs in is what limits that.

## Status

Early. The API may change before v0.1.0. License: Apache 2.0.
