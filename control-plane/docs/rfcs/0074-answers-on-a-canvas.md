# RFC 0074: Answers on a canvas

**Status:** Accepted, 2026-12-26. Builds on [RFC 0015](0015-runs-as-ag-ui-events.md) (runs as AG-UI events), [RFC 0043](0043-a-runs-own-tools-and-skills.md) (a run's own tools), [RFC 0050](0050-no-send-after-outside-content.md) (a run that read outside content), [RFC 0067](0067-subagents.md) (`subagent_run`, a tool the server itself serves), [RFC 0073](0073-the-plain-facts-of-an-approved-call.md) (what a decision wakes an agent with) and the approvals of RFC 0001. It uses [agent-canvas](https://github.com/agentfellows/agent-canvas) and its [RFC 0001](https://github.com/agentfellows/agent-canvas/blob/main/docs/rfcs/0001-agent-results-on-a-canvas.md) (agent results on a canvas).

## Summary

An application that puts an agent in front of people usually shows the agent's answers as text. Many answers are something else: a choice between options with a recommendation, a plan in milestones, a timeline, a table, a warning. agent-canvas is a small catalog of such blocks, drawn by a web component or a React component in the application's own theme. This RFC lets an agent of AgentFellows answer that way.

An agent with `canvas` turned on is given one more tool, `show`, served by the server like `subagent_run`, so every harness can call it. The server checks each call against the catalog, keeps the canvas with the run, and streams it on `/v1/runs/{id}/ag-ui`. The application's own backend reads it with its API key and hands it to its page. When a person chooses something, the page tells the backend, the backend posts the choice to a new endpoint, and the run wakes with the choice, minutes or days later, as it does after an approval. The console shows a run's canvas read-only.

The page never holds an AgentFellows key.

## Motivation

- **Answers are more than prose.** A decision written as three paragraphs hides the recommendation and gives the person no way to answer. A plan written as a list loses its stages.
- **Applications show agents in their own front end.** The owner's applications are web pages and landing pages that start a run and show what comes back. The agent does not live in a chat app. Today they receive text, so each one designs a screen by hand for each kind of answer.
- **Any harness must work.** An agent here is a CLI such as Claude Code or OpenCode in a sandbox. It has no window to draw in. It does have tools, and the server already serves some of them itself. One more tool reaches all of them.
- **Questions can wait.** An agent that asks "which of these?" may wait minutes or days for a person. A run cannot hold a sandbox that long. The wake after an approval already solves this, and a choice can use the same road.

## Words used here

- **Canvas:** one answer an agent showed, kept with its run. In A2UI terms, a surface.
- **Block:** one element of the catalog, such as a `Decision` or a `Timeline`.
- **Catalog:** agent-canvas's list of blocks as JSON Schema, with its instructions for agents. Its id is an address that ends in a version: today `https://agentfellows.dev/canvas/catalogs/results/v2/catalog.json`. The id is a name; nothing fetches it.
- **Question:** a `Decision` or a `Confirm` block, which waits for a person.
- **Choice:** a person's answer to a question: `{ choice, declined?, note? }`. `choice` is an option's id, or `null` when the person declined every option; `note` is words the person wrote with it.
- **The backend:** the application's own server, which holds the AgentFellows key.
- **The page:** the application's front end, in a browser or an app.

## Design

### 1. The flow

```mermaid
sequenceDiagram
    participant P as The page
    participant B as The backend (holds the key)
    participant S as fella-server
    participant A as The agent (a harness in a sandbox)
    P->>B: Ask for a plan
    B->>S: POST /v1/runs (agent with canvas on)
    S->>A: a session; its tools include show
    A->>S: show(blocks)
    S->>S: check against the catalog, keep the canvas
    B->>S: GET /v1/runs/{id}/ag-ui?known=n&wait=30
    S-->>B: a canvas event
    B-->>P: the canvas messages
    P->>P: draw with agent-canvas
    P->>B: the person chose
    B->>S: PUT /v1/runs/{id}/canvases/{canvas}/answers/{block}
    S->>A: a wake, with the choice as its task
```

1. The page asks the backend. The backend starts a run with `POST /v1/runs`, as every application does, usually with a `thread:` label so the conversation goes on.
2. The run's tools include `show` (section 2). The agent calls it with the answer's blocks.
3. The server checks the call (section 4), keeps the canvas (section 5) and puts it in the run's AG-UI events (section 6).
4. The backend reads the events with the SDK, picks out the canvas events and passes them on to the page in whatever way it likes: server-sent events, a socket, a poll.
5. The page draws them with agent-canvas.
6. The person chooses. The page sends the choice to the backend. The backend posts it (section 8). The run's agent is woken.

**Keys stay on the server.** The page holds no AgentFellows key and calls no AgentFellows address. The backend decides which run a person may see and answer, because only it knows who the person is. A project's API key is one key for the whole project, so a page that held it could read every run. The example (section 14) shows the backend as three small routes.

### 2. The tool, `show`

`show` is a `library` tool, served by the server as `subagent_run` is: `src/gateway.rs` adds it in `tools_of` after the project's catalog tools (`crate::subagents::tool_with` is added there the same way), and `done` hands its call to the new module `src/canvas.rs` (`"library" if tool.name == crate::canvas::TOOL`). The harness meets it through the same tool gateway and MCP relay as the rest, so it works for every harness the server runs, with no change to any of them.

- **Name and description:** `show`, with the description from the catalog's kit, so what the agent reads is the same everywhere.
- **Input schema:** the catalog's `show.json`, in full. agent-canvas's own trial found Claude and MCP clients follow the full schema well. A smaller model may do better with the short outline the kit offers; whether the server should offer it is an open question.
- **Flags:** `outside: false` and `sends: false`. A canvas goes to the project's own application and stays inside the project (RFC 0050); what the application then does with it is its business, and the canvas carries a mark when the run read outside content (section 10).
- **Not for subagents.** A child run started by `subagent_run` gets no `show`, as it gets no `subagent_run` of its own. Its answer goes up as text, and its parent shows what it chooses. A canvas on a child would be one the application never follows.
- **A run given its own tools** (RFC 0043) has `show` only when `tools` names it, and only when its agent has `canvas` on.
- **It answers at once.** `show` does not wait for a person. Its result says what was drawn and, when the canvas holds a question, tells the agent to finish its turn and that it will be woken with the answer. Holding a sandbox for days would cost money and break the run's time limit, and the wake already exists. This leaves out a tool like the kit's `await_choice`.

The gateway's own `conforms` check (`src/gateway.rs`) runs before any tool and looks only at types, required properties and items. It lets a call through that the full catalog would refuse, so the real check is the one in `canvas.rs` (section 4). A call so wrong that `conforms` refuses it (for example `blocks` that is not a list) comes back as a refused call with its reason, as for any tool.

### 3. The agent's setting and its prompt

`Settings` in `src/agents.rs` gains one optional field:

```
canvas: "results/v2"        # the catalog's short name; absent or "off" is off
```

- **`canvas: on`** is accepted when settings are saved and stored as the short name of the server's newest catalog. The setting is versioned with the rest: each save is a new revision, and a run reads the settings at its own revision (`tools_of` reads `agent_revisions` by `run.revision`). So a server upgrade never changes the catalog an existing agent uses, and an application whose page can draw only `v2` stays on `v2` when a `v3` comes.
- **Validation** is with the other settings checks in `agents.rs`: the name must be one the server has.
- **Where the instructions go.** The catalog's instructions (about 6 KB) are added to the run's prompt in `sessions::prompt`, straight after the agent's own instructions and before its notes, memory and task. They are the same text for every run of every agent on that catalog, so a model provider can cache them. The `show` tool's schema reaches the harness through the tool list as every tool's does, and for a harness without an MCP client, `shell_tools` lists it with the rest.
- **The kit's rules for writing answers** (one question to a canvas, which agent-canvas now also checks as a rule, so the server inherits it and one answer means one wake; no "None of these" option because the canvas adds it, and the others agent-canvas is writing) are part of those instructions. The server does not paraphrase them; it vendors the file.

### 4. Where the check runs

The call is checked in Rust, inside the server, against the catalog's JSON Schema file. There is no Node process, and the server does not call the kit.

**What the check is.** agent-canvas's check has two layers (`kit/check.js`): the catalog's JSON Schema, and a few rules a schema cannot say: totals across the whole answer (blocks, chart points), unique option ids, and a recommendation that must name one of the options. The server needs both, so it needs both in Rust.

**Recommended:**

1. **Vendor the catalog's files as data.** `control-plane/canvas/results-v2/` holds `show.json`, `results.json`, `instructions.md` and a file of conformance cases (section 12), copied from a tagged release of agent-canvas by `scripts/vendor-agent-canvas.sh`, with the tag and a checksum kept beside them, the way `vendor/agent-workspace` is. They are never edited here. This respects "products stay separate": the server uses the catalog's published files, as any application would, and none of agent-canvas's code.
2. **Validate with `boon`.** The server's own `conforms` says plainly that it does not check "anything else in a schema", and the catalog uses `oneOf`, `$ref`, `enum`, `const`, `maxLength`, `minItems`, `maxItems`, `pattern` and `additionalProperties`. A checker that skips a keyword it does not know would let a bad call through without a sound, which is the wrong failure for a check that protects a page. So a crate that implements JSON Schema 2020-12 is worth its cost. Step 1 measured the two candidates against the catalog's `show.json` with nine good and bad inputs (unknown component, extra property, `maxLength`, empty and oversized `blocks`, a nested bad option count and `enum`, a bad `pattern`). Both got every case right. Clean release builds used 4 jobs, and the crates counted are those not already in `Cargo.lock`:

| | `jsonschema` 0.67.0 (default features off) | `boon` 0.6.1 |
|---|---|---|
| Crates added | 24 | 8 |
| Clean release build | 23.4 s | 8.7 s |
| Licence | MIT | MIT OR Apache-2.0 |
| Network | none with default features off | none; reads local files only, and the schema is added by hand |
| Errors | one flat list of every `oneOf` branch | a tree of causes, one per branch |

   `boon` is chosen: a third of the crates, under half the build time, no features to cut, and a licence like the repository's. It compiles the vendored schema once, with no remote references. For a bad block inside `oneOf` both crates report the failure of all 14 branches, so the server keeps only the errors under the branch named by the block's `component` (or says which components are allowed when it is missing or unknown) before it writes the model's errors in point 4.
3. **Port the code-only rules by hand,** about 100 lines of plain Rust (`canvas::rules`), written from agent-canvas's own list of them and tested against the same conformance cases.
4. **Write the errors for a model.** The crate's messages are for programmers. `canvas.rs` turns each into "where (`blocks[1] (Decision).options[0].id`), what is wrong, what is allowed", capped at 12, as the kit's are, so a model can repair from them.

**Compared with the other ways:**

| Way | For | Against |
|---|---|---|
| Rust, as above | No new runtime; one process; fast; the check sits in the gateway beside the other checks | Two implementations of the code-only rules, flatten, the text form and the choice's message, which can drift |
| Call the kit (Node) | One implementation | Node inside a Rust server and a sandbox host; a process to start, watch and secure; the server's own tests would need Node; against the project's few-dependencies rule |
| Let the backend check | Nothing in the server | The agent's call happens in the server, so a bad call would be kept, and the agent would get no repair |
| Rust, a crate built from agent-canvas and vendored like `vendor/agent-workspace` | Written once by the people who write the catalog | Puts a Rust crate in a JavaScript project and makes the server depend on its internals; revisit if drift proves real |

**Drift is the real cost.** Four small pieces exist twice: the code-only rules, `flatten` (the nested answer made into A2UI's flat messages, 92 lines in the kit), the text form (`toText`, 243 lines) and the choice's message (`choiceMessage`, 104 lines). The cure is shared data: agent-canvas publishes conformance cases beside the catalog, each an input and the expected result (ok with its messages and text; or refused with the paths of the problems; or a choice with its message), and both implementations must pass the same file. A port that disagrees fails the server's tests at the next vendoring. agent-canvas's own `choice-context.js` already says it exists so "the renderer, the kit and the server all read an answer the same way and cannot drift", which is the same idea. The wording of an error is not compared, only its paths.

**Repair once, then the agent's words as text.** As the kit does. The server needs no counter of its own: a call is the second try when the run's previous `show` call (found in `agent_runtime.tool_calls`, as `gateway::history` reads it) was refused for repair. The first bad call is answered as an error that lists what to fix, and nothing is kept. If the next call is bad too, the server keeps a canvas of one `Text` block made from the agent's words (the kit's `salvage`, which is a fifth small port), marks it `fallback: true`, and tells the agent. Nobody sees a broken or empty canvas. A canvas the agent sends after a fallback is a new canvas; the fallback stays, as the record of what happened.

### 5. What the server keeps

Schema version 71 (the version is now 70 in `src/schema.rs`) adds three tables:

```
agent_runtime.canvases
  id           uuid  primary key
  project_id   uuid
  run_id       uuid
  n            int            -- 1, 2, 3 ... within the run
  catalog_id   text           -- the full id, version included
  answer       jsonb          -- the nested input, as it passed the check
  messages     jsonb          -- A2UI messages, made when the call was kept
  text         text           -- the text form, made then too
  fallback     bool
  outside      bool           -- the run had read outside content (section 10)
  created_at   timestamptz
  unique (run_id, n)

agent_runtime.canvas_answers
  canvas_id    uuid
  block        text           -- the question block's id, such as decision_1
  context      jsonb          -- { choice, declined?, note? }, as checked
  answered_by  text           -- the actor: the key's or the person's
  answered_at  timestamptz
  primary key (canvas_id, block)

agent_runtime.canvas_questions
  canvas_id    uuid
  block        text           -- the question block's id
  kind         text           -- decide or confirm
  question     text
  options      jsonb          -- [{ id, title }], as shown
  recommended  text           -- the option the agent recommended
  project_id   uuid           -- with created_at, indexed for section 15
  created_at   timestamptz
  primary key (canvas_id, block)
```

`canvas_questions` repeats, for each question on a canvas, what section 15 needs to list questions across runs without opening every canvas. It is written in the same transaction as the canvas, from the checked answer.

Everything is made once, at the moment the call is kept, and never made again. That is what lets old answers draw (section 7): the messages, text and catalog id stored with a canvas are the ones of that day, whatever the server has become since. The nested `answer` is kept as well because the React component takes it and because it is the checked input, the thing a later `flatten` fix would start from.

The `show` call is also recorded as a tool call, as every call is, with its arguments, for the audit trail.

### 6. The AG-UI events

A canvas is a `CUSTOM` event named `canvas`, in `agui::events`, as an approval is a `CUSTOM` event named `approval` and the run's cost one named `cost` (RFC 0015):

```json
{ "type": "CUSTOM", "name": "canvas",
  "value": { "id": "c0b1…", "n": 1, "surfaceId": "canvas_1",
             "catalogId": "https://agentfellows.dev/canvas/catalogs/results/v2/catalog.json",
             "messages": [ …A2UI createSurface and updateComponents… ],
             "text": "…", "fallback": false, "outside": false,
             "answers": { "decision_1": { "choice": "pg" } } } }
```

- **Key:** `canvas.{id}`, which never changes, so a client shows each once, as RFC 0015 asks.
- **Instead of the tool call.** For a `show` call the three tool-call events are left out and the canvas event takes their place, so a page that draws tool calls as cards does not draw the same answer twice, and the arguments (which can be large) are not sent twice. The call stays visible in the audit trail and the run page.
- **An answer** is a second event, `CUSTOM` named `canvas_answer`, with the canvas id, the block and the choice, key `canvas.{id}.answered.{block}`, so a page that streams marks the question settled. The canvas event is not rewritten.
- **`surfaceId`** is `canvas_{n}`, so two canvases of one run have two surfaces, and block ids such as `decision_1` need to be unique only within one.
- **What AG-UI and A2UI say about each other** (read in step 1). AG-UI defines [`CUSTOM`](https://docs.ag-ui.com/concepts/events) (`name`, `value`) as the extension point for application-specific events and asks teams to document them. It also defines `STATE_SNAPSHOT` and `STATE_DELTA` (one shared state per run) and `ACTIVITY_SNAPSHOT` and `ACTIVITY_DELTA` (`messageId`, `activityType`, `content`, `replace`; deltas are JSON Patch). Its page on [generative UI specs](https://docs.ag-ui.com/concepts/generative-ui-specs) says AG-UI "is not a generative UI specification" and "natively supports" A2UI, and names no event or field for it. A2UI's [specification](https://a2ui.org/specification/v1.0-a2ui/) lists AG-UI as a transport binding and leaves the location and format to that binding, and defines no AG-UI message. I found no AG-UI page that defines carrying A2UI. What exists is a convention in AG-UI's own repository, the package [`@ag-ui/a2ui-middleware`](https://github.com/ag-ui-protocol/ag-ui/tree/main/middlewares/a2ui-middleware): an `ACTIVITY_SNAPSHOT` with `activityType: "a2ui-surface"` and `content.a2ui_operations`, and a user's action returned in the next run's `forwardedProps.a2uiAction`. That return path does not suit this RFC, where the answer reaches the backend and the run wakes later, and the middleware's events belong to a live tool call. So the `canvas` event is a `CUSTOM` event whose `value.messages` holds the A2UI messages, valid AG-UI whatever else the protocol grows and the way the server already carries approvals. An activity event is an open question below.
- **Also on a plain read:** `GET /v1/runs/{id}/canvases` answers the run's canvases, each as above with its `answers`, for a backend that wants the state now and not the stream. It needs `runs:read` and, like the run's output, is refused to a viewer's session (`reads_run_content`), because it holds the run's words. A single canvas is `GET /v1/runs/{id}/canvases/{n}`.

### 7. Old answers still draw

- **The id carries a version.** The catalog is `https://agentfellows.dev/canvas/catalogs/results/v2/catalog.json` (agent-canvas settled the address in its RFC 0001; it is a name on the project's own domain, and the site may also serve the file there for people to read). A changed catalog that an older drawer cannot draw takes the next number, `v3`, a new id.
- **Compatible growth only inside a version.** agent-canvas keeps to this rule for `v2`: it may add an optional property, which an older drawer ignores. It does not add a block, make a property required, or remove or rename anything. Any of those is `v3`. The server asks agent-canvas to say this in its own RFC; this RFC depends on it.
- **The server keeps the catalog files of every version it has shipped,** side by side, so a canvas made on `v2` is still checked, drawn and answered by `v2` rules when `v3` exists. Only new calls use an agent's current catalog.
- **A canvas carries its catalog id,** so the page can tell whether its drawer knows it. When it does not, the page shows `text`, which every canvas has. The text form is how an old page, an email, a push notification, a mobile client and a log all read an answer.
- **The setting is pinned** (section 3), so an application upgrades its page first and its agent's `canvas` second, in its own time.

### 8. A choice

A choice is a new record and a new endpoint. It is not an approval.

```
PUT /v1/runs/{id}/canvases/{n}/answers/{block}
{ "choice": "pg" }                                  an option
{ "choice": null, "declined": true, "note": "…" }   none of these, with words
{ "choice": "pg", "note": "…" }                     an option, with words
```

This is exactly what agent-canvas's `canvas-action` event carries in `detail.context`, so the page passes it to the backend as it is and the backend passes it on. The block's name (`decide` or `confirm`) is known from the stored canvas and needs no argument. An optional `Idempotency-Key` works as on other creating requests (`src/idempotency.rs`).

**Why not an approval.** An approval gates an effect: it has a list of deciders with grades, a passkey or a session, an expiry, escalations, notices to people and a place in the console's approvals list. A question on a canvas is none of these things. If it were an approval, every question would raise a notice to the project's people and land in their inbox, and the application's own end users, who are outside the project's people, could not answer. A separate small record is simpler and keeps the two meanings apart. It takes the good habits of approvals: the row is locked while it is answered, so two answers arriving together are one after the other, the answer is audited, and the wake is sent once by its key.

**What the server checks.**

- The canvas and the block exist, and the block is a `Decision` or a `Confirm`.
- `choice` is one of the block's option ids (`proceed` or `stop` for a `Confirm`), or `null` with `declined: true`. A `Decision` always accepts a decline, because the canvas adds that option itself.
- `note` is text, trimmed, at most 1,000 characters. The server applies the same rule as agent-canvas's `cleanNote`, so the same note comes out of both.
- The body has no other properties.

**What it does.**

1. Keeps the answer in `canvas_answers` and appends `canvas.answered` to the audit chain: the canvas, the block, whether it was declined, and the length of the note, with none of its words (as RFC 0073's wake and RFC 0026's digest keep contents out of the chain).
2. Writes the agent's next message with the Rust port of `choiceMessage`: "You asked: Which database should we use? The person chose: SQLite [sqlite] (you recommended Postgres)." and, for a decline or a note, the kit's wording for those, which another helper of agent-canvas is writing at this moment. The server vendors that wording's cases and does not make up its own.
3. Wakes the run's agent with `runs::go_on` (`src/runs.rs`), as `proposals::wake_proposer` does: on the run's lane, with its labels, the same kind of work (RFC 0044), through the shift hook when there is one (RFC 0042), once for the key `canvas:{id}:{block}:answered`. A wake that fails is rolled back alone, as `proposals::resume` does, and never undoes the record that a person answered.
4. Answers `{ "status": "answered", "woken": true }`. `woken` is `false` when the wake is waiting (see below) or held by hours and caps.

**The same answer twice** is answered `200` with the first record and `"already": true`, and wakes no one a second time (the wake's key sees to that). **A different answer to a question already answered** is `409` with code `already_answered` and the first answer. A person cannot change their mind through this endpoint; the agent can ask again in a new canvas, which is a new question.

**The run's state decides what happens:**

| The run | The choice |
|---|---|
| Still going | Kept at once. The wake is sent when the run ends, by the hook where a child's end wakes its parent (`runs::wake_parent`), so one agent never has two runs at once on one piece of work. `woken: false` until then. |
| Ended `done`, or ended without finishing (`failed`, a spent budget, a lost session) | Kept, and the agent woken now, under the usual limits, hours and budget. A run that failed after it showed a question may be worth going on with. |
| Stopped (`cancelled`, by a person or the kill switch) | Refused with `409` and code `stopped`. A person said stop. The canvas is shown as closed. |
| Old, days later | The same as `done`. A question has no expiry in this RFC; an open question stays open (see Open questions). |

**A woken run without a `thread:` label** still runs: the wake's message carries the question and the choice, and the wake's `goal` quotes the first task (`runs::goal_of`). With a `thread:` label it is also given the earlier exchanges (RFC 0014), which is the better way, so the guide tells applications to give their runs one. One thing to settle in building: a conversation's exchanges hold a run's final `answer`, which does not hold what it showed. Step 3 adds each canvas's text form to the exchange, so a woken agent remembers what it asked.

### 9. Who may post a choice

An API key with a new scope, `runs:answer`, or a person's session. Not an approval's rule.

Approvals are decided by "a signed-in person, never an API key" (`decide_proposal` in `server/src/routes/proposals.rs`), because an approval releases an action the project's people must stand behind. A choice releases nothing. It is the application's end user telling the agent which option they prefer, and the project's people are usually not that user. The application's backend is the one that knows who its user is, so the backend posts the choice with a key.

- **`runs:answer` is its own scope,** so a backend can be given a key that answers canvases and nothing else, apart from `runs:start`. A key with every scope has it, as with every scope.
- **A person's session** may answer too (an operator trying an agent in the console). The console's canvas is read-only in this RFC, so nothing uses that yet; it costs nothing to allow.
- **The key can answer only runs of its project,** as every request is scoped. Within the project, the backend decides which of its users may answer which run. This is the same trust an application already has when it starts a run for a user and reads that run's output.
- **A choice is not an approval.** If an agent asks "may I send this email?" on a canvas and the person chooses yes, the agent is woken and may then call the sending tool, which still waits for a person's approval if the tool needs one, and is still refused after outside content by RFC 0050. A canvas cannot grant what a tool's own rules withhold. The guide says so plainly, in the page that teaches applications to use canvases.

### 10. Words from strangers

- **The mark.** Each canvas has `outside`, set when the canvas is kept, to what `memory::tainted` says of the run at that moment (it has called an outside tool that answered, was given untrusted memory or files, or carries it from a warm sandbox). Later reading cannot change words already shown, so the value is not recalculated. It is in the canvas event, on the read endpoint and in the console.
- **What the page does with it** is the application's decision. A research tool may show "drawn from web pages" beside the canvas; a landing page may refuse to draw a canvas with the mark and show a plain message.
- **The agent's own words stay data.** agent-canvas draws strings as text and never as markup, with `https` links only and no images, so an outside page's words in a block cannot become code or load anything.
- **A choice's note is the application's words,** like a task a backend passes to `POST /v1/runs`. It is not marked `outside` in the wake. The application is the one trusted to say who writes there. A backend that passes the words of anonymous visitors on is responsible for them, as it already is for a task. The note is capped, and the wake quotes it as a note and says it is the person's own words. If an application needs the stricter rule, it can set `task_outside` on its runs as RFC 0050 allows.
- **A canvas may show a link.** A person clicking it is a person's act, and RFC 0050's rule on opening pages binds the run, not the person. The mark exists so the page can warn.

### 11. Limits

- **Per call:** the catalog's own limits (200 blocks, 500 rows to a table, 1,000 points to a chart, 10,000 characters to a string) are in the schema and the code-only rules, and the call's JSON is at most 256 KB. A call over the limit is refused with the reason, which a repair may fix.
- **Per run:** at most 20 canvases, and 1 MB of canvases in all. The next `show` is refused with the reason, and the agent is told to answer in text. These are the server's settings, and an agent cannot change them.
- **Per choice:** the note at most 1,000 characters; the body at most 4 KB.
- **How long canvases are kept:** see section 16.

### 12. The text form, and not everyone using React

Every canvas is available three ways, and the page picks:

- **The web component,** `<agent-canvas>`, in any page with no framework, taking the A2UI messages the canvas event carries. Vue, Svelte, Angular and plain HTML use it as it is.
- **The React component,** `AgentCanvas` from `agent-canvas/react`, for React apps.
- **The text form,** `text` on every canvas, Markdown made by the server when the canvas was kept, for mobile apps without the drawer, email, push notifications, logs, and any backend written in Python or another language that cannot import agent-canvas's `toText`. This is why the server makes it, in Rust, from the same conformance cases.

The SDKs (`sdk/`, `sdk-python/`) are generated from `server/openapi.json`, so the new reads and the answer endpoint appear in both when the file is regenerated (`pnpm generate`, `uv run scripts/generate.py`). The AG-UI events are free-form JSON in the OpenAPI document, so each SDK's README documents the canvas event's shape by hand.

### 13. The console

The run page of the console (`control-plane/console/`) shows a run's canvases read-only: it loads `GET /v1/runs/{id}/canvases`, draws each with the `<agent-canvas>` component in the console's own theme (`follow-page`), marks a canvas with `outside` or `fallback`, and shows each question's answer with its note. It has no buttons. The console serves the component as a static file, as it serves its other pages, so no build step is added. A viewer's session does not see it, as it does not see the run's output.

### 14. The example

The example is the planner in [agent-examples](https://github.com/agentfellows/agent-examples), step 4 of agent-canvas's RFC 0001: a small web app where a person asks for a plan and receives it as a canvas. It uses the TypeScript SDK alone, a Node process with no build step and one page, as `examples/news-desk/` does.

- **The backend** holds the key (in its environment, as `news-desk` does) and has three routes: `POST /api/plans` starts a run of the planner agent (`canvas` on, a `thread:` label per visitor) and answers the run's id; `GET /api/plans/{run}/events` follows `/v1/runs/{id}/ag-ui` with `known` and `wait` and passes only the `canvas`, `canvas_answer` and `RUN_FINISHED` events to the page as server-sent events; `POST /api/plans/{run}/choice` takes the page's `canvas-action` detail and puts it to the answer endpoint, after checking that the run is one this visitor started.
- **The page** loads `<agent-canvas>`, feeds it each canvas's messages, and on `canvas-action` posts the detail to the backend. It holds no key and calls no AgentFellows address; its network panel shows only the app's own routes.
- **What it proves,** each as a test or a recorded run: a plan arrives as milestones; a question arrives as a decision with the recommendation marked; choosing wakes the agent and the next canvas builds on the choice; a visitor who closes the page and returns the next day finds the question still open and answers it; "None of these" with a note reaches the agent; an answer posted twice wakes once; a run that read a web page shows its mark; a bad call from a small local model falls back to text; and the page works with the text form alone.

### 15. Every question and its answer, across runs

A run's canvases show one run. An operator also wants to look back over many: which questions agents asked this week, which are still waiting, and how often people took the agent's recommendation, declined every option, or added a note.

- **`GET /v1/questions`** lists the project's questions, newest first, from `canvas_questions` joined with `canvas_answers`. Filters: `since`, `until`, `agent`, `state` (`open` or `answered`), `outcome` (`recommended`, `other`, `declined`), and a `cursor` for paging, as the run list pages. Each item carries the run's id, the canvas's `n`, the block, the question, its options, the recommended option, and the answer if there is one: the context, who answered and when.
- **Who may read it:** a key with `runs:read`, or a person's session, and like the run's output it is refused to a viewer's session (`reads_run_content`), since questions and notes are the run's words.
- **The console's Questions page** shows the same list with those filters, and above it three plain figures for the chosen period: questions asked, the share answered with the recommendation, and the share declined. It has no buttons, as the run page has none. It sits beside the approvals page, whose decisions are a different thing: an approval releases an effect, and a question only informs the agent.
- **Notes stay where they are.** The list shows a note's words, read from the answer itself. The audit chain keeps only that an answer was given and the note's length (section 8), so people's own words are not copied into the audit log.

### 16. How long canvases are kept

Runs are kept until someone deletes them, and a deleted run's canvases, questions and answers go with it. Some owners must keep less, for privacy law or their own rules, so canvases get a limit of their own.

- **A project setting, `canvas_days`,** set by an admin: absent means canvases are kept as long as their run, as today. A number from 1 upward means a canvas older than that many days is deleted, with its questions and answers.
- **A daily prune** deletes them, as `connection_events::prune` does for connection events, in batches so a large project does not hold a long lock. Each prune writes one `canvas.pruned` entry to the audit chain with the count.
- **After the prune,** the run keeps its own record (its task, output and events). The `show` call stays in the tool-call record, as every call does; an owner who must remove that too deletes the run. An answer posted for a pruned canvas is refused with 410 `gone`, and the page shows the text it already has.
- **The question of expiry** (Open questions) is separate: an expired question would stay on view as closed, and a pruned canvas is gone.

## Alternatives considered

- **MCP Apps,** where a tool ships its own HTML page for a host to show. It suits a tool whose author designs its screen. An agent's own answers have no tool author, the page cannot follow the application's theme, and the application would need an MCP host in its front end.
- **A local browser page,** as agent-canvas's own MCP server opens for one person on one machine. It is right for a developer trying an agent on their laptop. A web application's visitors are on other machines and need the answer in the application's page.
- **Agents writing HTML, shown in a sandboxed frame.** It gives the agent total freedom and the application little control. Each answer looks different and ignores the application's theme, a narrow pane is left to the agent's luck, and the page cannot read a choice back without a protocol of its own. A frame contains what an agent that read a stranger's page might write, and still leaves the page to be an agent's. A fixed catalog the backend chooses (section 3) keeps the application in charge of how everything looks and what an agent may ask. The agent sends only data.
- **Markdown only.** It reads everywhere and is kept as the text form. It cannot ask a question or draw a chart.
- **The agent returns the blocks in its final text,** for the application to parse. It needs no tool, and it needs a parser, a repair loop and a place to keep the result in every application. Doing it once in the server, with the check, the repair and the record, is the point of this RFC.
- **A hook that the application calls to check.** A check that the application owns makes the agent wait on the application, and cannot repair inside the run.
- **A choice as an approval.** Settled above: it would reach the project's people and shut out the application's users.
- **`show` that waits for the answer,** as the kit's `await_choice` does. It holds a sandbox for as long as a person takes. The wake does the same work for free, after the run has ended.

## Security considerations

- **The page holds no key.** The backend does, and decides who may read and answer which run. A page that needed a key would give every visitor the project.
- **No code from the agent.** Blocks are data, drawn as text by a renderer that never makes markup from a string, with no images and no remote resources.
- **The server checks the agent's call, and the page's choice.** Nothing unchecked is kept, and a choice must be one the canvas offered, so a backend's bug or a visitor's tampering cannot put words in the agent's mouth beyond a note of 1,000 characters.
- **A choice is not an approval,** and the rules of tools, approvals and outside content (RFC 0050) all still hold after a wake.
- **A stranger's words** in a canvas carry the `outside` mark; a note carries the application's trust, as a task does.
- **Size and number limits** keep one run from filling the database or a page.
- **The vendored catalog** is data pinned by a tag and a checksum, and its schema is compiled with remote references off, so a schema cannot make the server fetch anything.
- **An unknown catalog id** is refused when settings are saved, so it is never found out at run time.
- **Audit:** `canvas.shown` (the canvas, its catalog, its size) and `canvas.answered` (see section 8) are in the chain, without contents.

## Open questions

- **The outline schema** for small models: a setting such as `canvas: results/v2 outline`, or the server chooses by the model.
- **Expiry.** Questions never expire here. An application that wants one can ask in its own page. A setting for a number of days, after which the canvas shows as closed, is easy to add.
- **Canvases with a replace.** An agent that corrects a canvas could replace one by `n`. The first version only adds.
- **An activity event for A2UI clients.** Also sending each canvas as an optional `ACTIVITY_SNAPSHOT` (`activityType: "a2ui-surface"`, `messageId: "a2ui-surface-{id}"`, `content: { a2ui_operations: messages }`) would let clients built on `@ag-ui/a2ui-middleware` draw it with no work. That is the convention of that middleware, not the AG-UI specification, so it is left out for now and could be a setting later.
- **A catalog of a project's own.** A project with its own blocks would need its own catalog ids. Nothing here prevents it, and nothing here offers it.

## Steps

1. **Read, vendor, measure.** Read AG-UI's specification on events for interface state and write down what it says. Add `scripts/vendor-agent-canvas.sh` and the vendored `v2` files. Measure `jsonschema` and `boon` (crates added, build time) and pick. Exit: the choice and the numbers written in this RFC, and the vendored files checked by a test that fails when the checksum differs.
2. **The check.** `src/canvas.rs`: the schema check, the code-only rules, the errors for a model, `flatten`, the text form and `salvage`, all passing agent-canvas's conformance cases. Exit: the cases pass, including a stranger's sentence in a `title`, a table of 501 rows refused, and a recommendation that names no option.
3. **The tool, the setting and the record.** `canvas` in `Settings`; `show` in `tools_of` and `done`; the instructions in the prompt; schema 71 with the three tables; the repair-once rule from `gateway::history`; the limits; `canvas.shown` in the audit chain; the canvas events in `agui::events`; `GET /v1/runs/{id}/canvases`. Exit: a server test where a fake harness calls `show` badly, is repaired, and calls it well; another where it fails twice and a fallback canvas is kept; the events listed in order and each key stable; a subagent has no `show`; and a conversation's next run is given the canvas's text.
4. **Choices.** `PUT …/answers/{block}`, the scope `runs:answer`, the wake with the port of `choiceMessage`, the run-state table, idempotency and the 409s. Exit: tests for each row of the table, an answer posted twice (woken once), a different second answer (409), a note cut at 1,000 characters, and a key without the scope refused.
5. **The SDKs, the console and the guide.** Regenerate both SDKs from `openapi.json`; the console's read-only canvas; a guide page, "Showing answers on a canvas", with the backend's three routes. Exit: both SDKs call the new routes in their tests; the console draws a recorded run's canvas and its answer.
6. **Looking back and keeping less.** `GET /v1/questions` with its filters and paging; the console's Questions page; the project setting `canvas_days` and the daily prune with its audit entry; 410 `gone` for a pruned canvas. Exit: tests for each filter and the page's three figures on recorded data, a viewer's session refused, and a prune that deletes only what is older than the setting.
7. **The example and a live run.** The planner in agent-examples, with Claude Code and with a small local model, against a real server. Exit: the list in section 14, recorded as a run in `bench/` with its raw results, as measurements are kept.

## Implementation status

Step 1 is built: the catalog is vendored from agent-canvas commit `00c66ad` into `control-plane/canvas/results-v2/` (with `conformance.json`, version 1) by `scripts/vendor-agent-canvas.sh`, `tests/canvas_vendored.rs` fails when a file differs from `SHA256SUMS` or the catalog is not the v2 address, and the crate is chosen (`boon`, section 4). Its exit is met. `boon` is added to `Cargo.toml` in step 2.

Step 2 is built: `src/canvas.rs` and `src/canvas/` hold the schema check (`boon`, compiled once from the vendored `show.json`, its cause tree cut to the branch the block's `component` names), the code-only rules (`rules`), the sentences for a model (`check`), `flatten`, the text form (`text`, with a small port of the narrow Markdown), the choice's message (`choice`), and `salvage` with the fall-back (`salvage`). `tests/canvas_conformance.rs` runs every case of `conformance.json` (180: 82 check, 10 flatten, 28 text, 41 choice, 19 salvage) and the exit's three named cases. Its exit is met. Nothing is wired into the server yet: step 3 does that. One thing step 3 should know: a `serde_json::Value` (and a `jsonb` column) keeps an object's keys sorted, so `salvage` on a stored call reads a block's words in alphabetical key order, where the kit reads them in the order the agent wrote them. `salvage_json` takes the call's own text and keeps that order; use it where the raw arguments are at hand.

Step 3 is built: `canvas` in `Settings` (`on` saved as `results/v2`, `off` as none, any other name refused, saved with the revision), `show` in `tools_of` (not for a subagent; for a run given its own tools only when it names it) and the catalog's instructions right after the agent's own in the prompt, `src/canvases.rs` (the tool, the check and the repair, the limits, the record), schema version 71 (`canvases`, `canvas_answers`, `canvas_questions`; the answers table is written in step 4), `canvas.shown` in the audit chain, the `canvas` AG-UI event, `GET /v1/runs/{id}/canvases` and `/{n}`, and a conversation's next run given each canvas's text. Its exit is met by tests in `server/tests/api.rs`. Where the RFC left a choice, this is what was chosen:

- **`show` is not put through `conforms`.** The RFC lets `conforms` refuse a call first, but that refusal is not recorded in `tool_calls`, so a model that keeps sending `blocks` as text would be refused for ever and never reach the fall-back. `show` goes straight to `canvas::check`, whose sentences a model can repair from, and a call of the wrong shape is a first try like any other.
- **"In a row" is the run's previous `show` call,** whatever calls came between. A call refused for repair is recorded with the rule `canvas-repair`; the next `show` that fails the check, found by `gateway::history`, is kept as a fall-back. A call refused by a limit (`canvas-limit`) is not a try, and after a fall-back the next call is a first try again.
- **The raw arguments reach `show`.** The MCP door keeps the text of `params.arguments` beside the parsed value (`serde_json::value::RawValue`) and passes it to the gateway, so `salvage_json` reads a block's words in the order the agent wrote them, as the kit does.
- **The tool's description is a copy of the kit's `SHOW_DESCRIPTION`** (`canvas::SHOW_DESCRIPTION`, from agent-canvas commit `00c66ad`), because the vendored files hold the schema and the instructions but not that sentence. Its schema is `show.json` whole, less `$schema` and `$id`, as the kit leaves them.
- **A canvas event replaces every `show` call's events,** also those of a call refused for repair or by a limit, which kept no canvas. The call stays in the run's tool calls and the audit chain. The event is placed where its call was, found by the canvas number the call's result carries, so no column links them.
- **The 1 MB is counted in the arguments' bytes** (`octet_length(answer::text)`), and the canvas number is the largest so far plus one, so step 6's prune cannot make two share one.
- **`outside` is `memory::tainted`** at the moment the canvas is kept: the run read outside content, was given untrusted memory or files, or carries it from a warm sandbox.
- **A conversation's exchange gains `shown`,** the text form of each canvas the run showed (each cut at 1,500 characters), told after the answer in the prompt, in the quiet turn before folding and in the fold. A run that only showed a canvas is quoted as "(no words, only a canvas)".
- **The console keeps `canvas` when it saves settings,** since it sends the whole document; it has no control for it yet (step 5).

Step 4 is built: `PUT /v1/runs/{id}/canvases/{n}/answers/{block}`, the scope `runs:answer`, `canvases::answer` and `canvases::wake_answers` (`src/canvases.rs`), the `canvas_answer` event, `canvas.answered` in the audit chain, `runs::end` waking a run that was still going, and the call in both SDKs and the Rust client. Its exit is met by seven tests in `server/tests/api.rs`. There is no schema change: the INSERT-only grant of `canvas_answers` is all it needs, and V71 is as released. Where the RFC left a choice, or was short, this is what was chosen:

- **The scope is separate and narrow.** `runs:answer` is in no preset of the console's key form and is not part of `runs:start`. An operator's and an admin's session hold it; a viewer's and a device's do not. A key with it alone can answer and nothing else, and it reads only what its own request answers: the first answer, on a refusal.
- **The run's row is locked** (`FOR UPDATE`, as `show` does) instead of the answer's row, for two reasons. The server's database role may not `UPDATE` the canvas tables, and a lock on the run also stops the run from ending between the moment the answer reads its state and the moment it is kept, which would lose the wake. Two different answers made at once are one after the other: one `200` and one `409`.
- **The run-state table as built** completes the one in section 8. Going (`queued` or `running`): kept, `woken: false`, woken by `runs::end` when it ends in any way but a stop, with the wake's own key so nothing is sent twice. Ended `done`, `failed`, `budget_exceeded`, `timed_out`, `interrupted`, `guardrail` or `blocked`: kept and woken now. Ended `cancelled`: `409 stopped`, kept nothing, but a repeat of an answer made before is still `200 already` because it is the stored one, and no wake is sent. `410 gone` for a pruned canvas waits for step 6.
- **The order of checks:** run and canvas (`404`), the body's shape and the choice against the canvas (`400` or `422`, whatever the state), an answer already kept (`200 already` or `409 already_answered`), a stopped run (`409 stopped`), then the answer is kept and audited. So a wrong choice is refused even to a canvas that is closed, and a repeat does not need the run to be open.
- **Codes and statuses.** The check's codes are the response's `error.code`: `bad_action` (the body is not a choice, has another property, or is over 4 KB) is `400`, and `unknown_block`, `unknown_action`, `wrong_block_kind`, `decline_not_offered` and `unknown_option` are `422`. The action's name is not sent: the server reads it from the question's kind in `canvas_questions`, and a block that is no question is asked as `decide`, so it answers `wrong_block_kind` when it exists and `unknown_block` when it does not. A body that is a plain option id (which the kit's reader also accepts) is refused: the body is an object. The `409` for `already_answered` adds the first answer as `error.answer`.
- **The response** is `{ status: "answered", answer, woken }` for a new answer and `{ status, answer, already: true }` for a repeat, whose `woken` is left out because the first request did the waking. The `answer` is the kept context, with the note trimmed and cut as `cleanNote` does.
- **The wake's `outside` mark is the canvas's.** The note is the application's words, but the question and the options quoted in the message are the agent's, written after whatever it had read, so the wake carries the canvas's `outside`, and the woken run is held back from sending as RFC 0050 asks. The wake's source is `canvas`, and its data names the canvas, the run and the block.
- **The event comes right after its canvas,** as `canvas.{id}.answered.{block}` (the RFC's key, not `answer`), with the canvas `id`, its `n`, the `block` and the `answer`, so a client counting events sees the list grow and a client that dedupes by key sees one new key.
- **The audit entry** `canvas.answered` is made by the actor of the request (the key or the person), with the run, `n`, the block, `declined` and `note_chars`, and no words. The choice's option id is left out too.
- **A failed wake is tried again by a repeat.** It is rolled back alone with a savepoint and reported, and the answer stays, with `woken: false`. The same answer sent again is a `200 already` that calls `go_on` once more under the same key `canvas:{id}:{block}:answered`, when the run has ended and was not stopped. agent-shift keeps the key in a unique index on its wakes (`agent`, `dedup_key`), so a second call in a new transaction asks for nothing when the first wake happened and makes the wake when it did not. `woken` on a repeat says whether the wake exists after the call. A run still going and a stopped run give `woken: false` on a repeat.

Left for steps 5 and 6: the guide page and the console's read-only canvas (step 5), `GET /v1/questions`, `canvas_days` and `410 gone` (step 6). The answers' `answered_by` and time are stored and not yet shown on any read.

Step 5 is built: both SDKs were regenerated in steps 3 and 4, and this step adds their READMEs' sections and tests (a real server for the setting, the reads and the 404 of an answer; a stand-in transport for what the Python methods send), the console's read-only canvas, the agent settings' switch for `canvas`, and the guide page `docs/guide/src/canvas.md`, "Show answers on a canvas". Its exit is met. Where the RFC left a choice, this is what was chosen:

- **The renderer is copied, not built.** `scripts/vendor-agent-canvas.sh` also copies agent-canvas's renderer (`renderer/*.js` and `renderer/blocks/*.js`, plain ES modules with no dependencies) into `console/canvas/`, at the same commit as the catalog, with `SOURCE`, `LICENSE` and `SHA256SUMS`. `tests/canvas_vendored.rs` fails when a copy was edited or the two copies come from different commits. `console.rs` serves each file at `/canvas/...`, and a test checks every file of `blocks/` is served. Constructed stylesheets and `style.width` are allowed by the console's policy, so no policy was loosened. It is loaded the first time a run with a canvas is opened, and the type check does not follow it.
- **`console/canvases.js` draws a canvas with `<agent-canvas theme="follow-page">`,** then `settle` for each answer, so an answered question shows what was chosen and the note. Since the component has no read-only mode, a canvas that has a question without an answer is shown as its `text` form with the line "Waiting for an answer", so no button is drawn that does nothing. A canvas of a catalog the console does not know, and a fall-back, are shown as `text` too. `outside` and `fallback` are tags.
- **Who answered, and when,** is not on the read (`answers` holds only the context), so the console cannot show it. Step 6 can add `answered_by` and `answered_at` to each answer if the Questions page wants them.
- **The guide has no `settings.md` entry,** since that page lists `FELLA_` variables and `canvas` is an agent's setting. The page is linked from the SDK page, "Create and run agents", "Show a run's progress", the console tour and the console's own settings page.

Step 6 is built: `GET /v1/questions`, the console's Questions page, `canvas_days` with its daily prune, and `410 gone`. Its exit is met by two tests in `server/tests/api.rs` (every filter, paging, the figures, a viewer refused; the prune, the audit entry, the 410s and the numbering after a prune), one in the Rust client's tests, and the console's type check. Schema version 72 (hash in `tests/keys.rs`). Where the RFC left a choice, or was short, this is what was chosen:

- **Paging is by a cursor of the last item** (its time, canvas and block), since the run list has no cursor to copy: `limit` is 1 to 200 (50 when absent) and `cursor` is the one the last page gave, `null` on the last page. Order is time, then canvas, then block, newest first. `since` is inclusive and `until` is exclusive. `agent` is the agent's id, as `agent_id` is on the run list.
- **The three figures are the server's,** in `summary` beside the list, so the page need not read every question. They count the period and the agent asked for and ignore `state`, `outcome` and the page, so the figures stay those of the period when a filter narrows the list. The two shares are over answered questions: `recommended` and `declined` over `answered`. A declined answer is never counted as taking the recommendation.
- **An item's `answer` is the context with `answered_by` and `answered_at` beside it,** and `outcome` says `recommended`, `other` or `declined`, or is `null` while open. A canvas read still gives each answer's context alone: the page that draws it needs nothing more, and `answered_by` and `answered_at` are on the list for whoever wants them.
- **Who may read it:** `runs:read`, and a viewer's session is refused as for a run's output (`reads_run_content`), the page and its menu item are hidden from viewers.
- **`canvas_days` is its own small table** (`canvas_settings`), written like `warm_settings`, as a section `canvas` of the settings document and by `GET` and `PUT /v1/canvases/settings`. The change needs `policy:write`, which an admin holds and an operator does not, because it deletes. A number from 1 to 3650, or null to keep.
- **The 410 is a high-water mark on the run,** `runs.canvases_pruned`: the highest canvas number a prune deleted. A number from 1 up to it that is not in `canvases` is `gone`; any other missing number is `not_found`. It needs no tombstone rows and also stops `show` from numbering a new canvas as a deleted one (the number is the largest of the kept and the mark, plus one). A run's canvases are deleted oldest first and numbered in the same order, so one number is enough. The list of a run's canvases just leaves a deleted one out.
- **The prune** runs once a day from the worker (and at its start), 500 canvases a transaction, as the system actor `canvas-prune`. Each transaction writes `canvas.pruned` for each project it touched, with `canvases`, `answers`, `questions` and `canvas_days` and no words, so a very large prune writes one entry for each batch. The server's role is granted `DELETE` on the three canvas tables and `UPDATE (canvases_pruned)` on runs.
- **A new error, `Error::Gone`,** is answered `410` with the code `gone`. An answer to a deleted canvas is refused with it, a repeat of an answer made before as well.

Step 7 is built: the planner is in [agent-examples](https://github.com/agentfellows/agent-examples) (its `planner/` folder), and the list in section 14 was run against a real server and recorded in [`bench/canvas/`](../../bench/canvas/README.md), with its scripts, every trial's raw result and the rounds set aside. Claude Code on DeepSeek did every item (a plan as milestones, a decision with the recommendation marked, a choice that woke the agent, a question answered after its run had ended, "None of these" with a note, an answer posted twice waking once, the `outside` mark, and the page working in headless Chrome and with the text form alone). The small local model, Qwen 3.5 9B, did well on OpenCode and mostly did not call `show` on Claude Code; the fall-back to text happened by itself in 3 of 22 trials and was not forced. Two things the run found are open: the answer's reply does not say which run it woke, so the example finds it by listing the visitor's thread, and `fella agents add` cannot set `canvas`. Where the RFC was short, the example adds a fourth route, `GET /api/plans/{run}/next`, for the woken run. Only what the table in the bench's README shows is claimed.
