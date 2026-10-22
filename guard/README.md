# agent-guard

Deterministic guardrails for AI agents' tool calls: rules as data, checked against what the agent's own run actually returned.

An agent can be told not to invent facts or mention people, and still do it. agent-guard checks each tool call before it runs, with rules that decide the same way every time and no model in the loop:

| Rule | Stops |
|---|---|
| `deny_pattern` | an argument matching a regular expression, such as an `@handle` in a post |
| `max_length` | an argument longer than a number of characters |
| `max_calls` | a tool called more than a number of times in one run; with the tool `*`, all tools together |
| `max_repeats` | the same call getting the same answer more than a number of times in a row in one run: an agent caught in a loop. On `*`, `except` leaves out tools whose repeat is always fair |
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

The application keeps each run's calls and results and passes them in. agent-guard keeps no state and knows nothing of what a run, an agent or a tool is beyond its name.

## Status

Early. The API may change before v0.1.0. Apache 2.0.
