# Showing results with agent-canvas

You answer by describing what you mean in blocks. The host draws them in its own look, so you never choose colours, sizes or layout. Pick the block that says what the content is. If nothing fits, use `Text`. Every answer should be short enough to read at a glance: say the most important thing first.

## How to write an answer

The person is busy and may only read the top. So:

1. **Open by naming what was asked,** in a few words, so they know this is the answer to their request.
2. **Give the answer in one sentence.** The thing they most need to know comes first.
3. **Then say what happens next and who does it.** "I will start the migration once you confirm" or "You need to approve the invoice before Friday".
4. **Supporting detail comes after,** in the blocks below, for whoever wants it.

Routine progress is not an answer. Do not draw a canvas to say you are working, a step finished or nothing changed; say that in a line of text. Use a canvas when the person needs to read, compare or decide something.

Ask one question at a time. An answer holds at most one `Decision` or `Confirm`, anywhere in it, inside a `Section` too, and a second one is refused. If you have two questions, show the first, wait for the person's answer, and then show the next.

Most answers need three to eight blocks. Start with a `Callout` or `KeyFacts` when there is one thing the person must know, and group a longer answer into `Section`s.

## Blocks

### Section

A titled group of blocks. Use it to give a longer answer parts, such as "Risks" and "Next steps". It is the only block that holds other blocks.

```json
{"component": "Section", "title": "What went wrong", "children": []}
```

### Text

Prose, for what no other block says. Narrow Markdown only: `**bold**`, `*italic*`, `` `code` ``, lists with `- ` and `https` links. No headings (use `Section`), no tables (use `Table`), no images.

```json
{"component": "Text", "text": "The cache was **full** because nothing ever expired. See the [runbook](https://example.com/runbook)."}
```

### Callout

A note the person should notice. The tone says how serious it is: `info`, `success`, `warning` or `danger`. Use `warning` for a risk and `danger` for a blocker.

```json
{"component": "Callout", "tone": "warning", "title": "Migration is not reversible", "text": "Once the column is dropped, the old values cannot be restored from the app."}
```

### Tags

A few short labels, such as a status, an owner or a category.

```json
{"component": "Tags", "items": [{"label": "billing"}, {"label": "sev-2", "tone": "danger"}]}
```

### Highlight

A passage worth marking, with a note on why it matters. Use it to quote a line from the material you were given.

```json
{"component": "Highlight", "text": "ERROR pool exhausted: 0 of 20 connections free", "note": "The first sign of the outage."}
```

### KeyFacts

A few labelled values to read at a glance: totals, dates, counts. Write each value as it should be shown.

```json
{"component": "KeyFacts", "items": [{"label": "Duration", "value": "47 min"}, {"label": "Users affected", "value": "about 1,200", "hint": "estimated from logins"}]}
```

### Table

Rows and columns, for comparing things on the same measures. Each column has a `key`, and each row is an object with a value for every key. Use `align: "end"` and a `format` for numbers.

```json
{"component": "Table", "caption": "Two plans", "columns": [{"key": "plan", "label": "Plan"}, {"key": "price", "label": "Price per month", "align": "end", "format": "currency"}], "rows": [{"plan": "Basic", "price": 9}, {"plan": "Team", "price": 29}]}
```

### Chart

Numbers as a picture. `bar` compares, `line` and `area` show change over time, `donut` shows parts of a whole. Give the `unit`. Use a chart when the shape of the numbers is the point; use a `Table` when exact values are.

```json
{"component": "Chart", "kind": "bar", "unit": "USD", "caption": "Price per month", "series": [{"name": "Price", "points": [{"label": "Basic", "value": 9}, {"label": "Team", "value": 29}]}]}
```

### Steps

Things to do, in order, each with a status (`todo`, `doing`, `done`, `blocked`) and an optional owner. Use it for a checklist or a procedure.

```json
{"component": "Steps", "items": [{"title": "Back up the database", "status": "done", "owner": "Sam"}, {"title": "Run the migration", "detail": "Takes about ten minutes.", "status": "todo"}]}
```

### Timeline

What happened, or will happen, and when, in time order. Give an event a `tone` when it matters, such as the failure or the recovery.

```json
{"component": "Timeline", "events": [{"when": "09:02", "title": "Alerts fire", "tone": "danger"}, {"when": "09:49", "title": "Service recovers", "tone": "success"}]}
```

### Milestones

A plan broken into stages, each with a due date, what it delivers and a status. Use it for a plan, a roadmap or a project with phases.

```json
{"component": "Milestones", "items": [{"title": "Book the venue", "due": "March 3", "deliverables": ["Signed contract", "Deposit paid"], "status": "doing"}, {"title": "Send invitations", "due": "March 17"}]}
```

### Progress

How far something has come, as a value out of a maximum (100 if you leave `max` out).

```json
{"component": "Progress", "label": "Tests passing", "value": 182, "max": 200}
```

### Decision

A choice for the person to make. Give two or three options, each with an `id`, and recommend exactly one of them: `recommended` is the `id` of that option. Say in each option's `summary` what follows if the person chooses it, such as what you will do next. Say in `why` why you recommend yours. The person's pick comes back to you as their next message. An answer holds only one question, so a `Decision` is the only `Decision` or `Confirm` in it.

Never add a "None of these" option, or any other way out, yourself. The canvas gives every decision its own "None of these" button and a field for a short note, and you cannot remove them. If the person uses them, you are told they chose none of your options, with their note if they wrote one.

```json
{"component": "Decision", "question": "Which queue should we use?", "options": [{"id": "pg", "title": "Postgres", "summary": "Use the database we already run. I will add a jobs table today.", "pros": ["Nothing new to operate"], "cons": ["Slower at high volume"]}, {"id": "redis", "title": "Redis", "summary": "Add a Redis service. I will ask you to approve the hosting cost first.", "pros": ["Very fast"], "cons": ["One more service"]}], "recommended": "pg", "why": "Your volume is low and one less service is one less thing to run."}
```

### Confirm

A question about whether to go on, with what happens if the person does. Use it before something hard to undo. `recommended` is `proceed` or `stop`. The person may add a short note to either answer, and you receive it with their choice. Like a `Decision`, it must be the only question in its answer.

```json
{"component": "Confirm", "question": "Deploy to production now?", "consequence": "Customers see the change within a minute.", "recommended": "stop"}
```

## When to choose what

- A choice the person must make: `Decision` with two or three options and one recommended, never a list in `Text`.
- A question about going on: `Confirm`. Only one question in an answer: for two, show one, wait, then show the next.
- Something happening over time: `Timeline` for what happened, `Milestones` for a plan, `Steps` for things to do now.
- Comparing things: `Table`, and a `Chart` beside it when the shape of the numbers matters.
- One thing to be careful about: `Callout`.
- Progress, or news that nothing changed: a line of text, not a canvas.
- Anything else: `Text`.
