# RFC 0068: Subagents of other agents

**Status:** Accepted, 2026-12-16; built, all three steps, and measured, 2026-12-16. Builds on [RFC 0067](0067-subagents.md) (subagents), [RFC 0041](0041-child-runs.md) (child runs), [RFC 0043](0043-a-runs-own-tools-and-skills.md) (a run's own tools and skills) and [RFC 0050](0050-no-send-after-outside-content.md) (no send after outside content).

## Summary

An agent's settings name the other agents of its project it may hand work to, and each agent says in one line what it is for. `subagent_run` takes an `agent`, one of those, and the subagent is a run of that agent, with its instructions, model, tools and limits. The model chooses which agent from each one's line, as Claude Code's model chooses a kind of subagent from its description. A costly agent can hand lookups to a cheap, fast one, and a generalist can hand a piece to a specialist, each piece a run under its own agent's limits and budget.

## Terms

- **Parent:** the run that calls `subagent_run`.
- **Helper:** an agent another agent may hand work to, named in that agent's settings.
- **About:** an agent's one line on what it is for, read by the agents that may hand it work.

## What exists today

- **A subagent is the same agent** (RFC 0067): the parent's instructions, model, harness and tools, narrowed by `tools` and `skills`.
- **A child run can be any agent** (RFC 0041): an application asks for one with `parent_run_id` on `POST /v1/runs`. The agent cannot.
- **Briefs** (RFC 0025): a lead plans a person's request, hands pieces to members by name, and ends with a proposal a person decides. A brief is opened by a person, has a budget and a plan of its own, and runs over many wakes.
- **An agent has no description.** Its name, role and instructions are all that say what it does, and its instructions are written for itself.
- **A child's task carries its parent's taint**: when a run starts, `memory::passed_on` marks its task as outside content if its parent read outside content, so it sends nothing unasked (RFC 0050).

## Problem

A subagent today has its parent's model and instructions, so every piece of a task costs what the parent costs and is done as the parent does it. An agent on a large model that hands three lookups to subagents pays the large model four times. An agent cannot ask the project's researcher for sources or its checker for figures, though an application can, and a brief is too heavy for one piece of one run: it needs a person to open it and ends in a proposal.

Measured for RFC 0067 with qwen3.5:9b, three small lookups split among subagents took twice the time and four to five times the tokens of doing them alone: the subagent's fresh start is its cost. A helper on a cheaper model, with instructions written for that piece, makes the start cheaper.

## Design

### 1. The setting `about`

Every agent's settings gain `about`: what it is for, in one line, at most 200 characters, such as "Reads web pages and help articles and answers with the facts and their sources." It is for the agents that may hand it work, and for people reading the agent's page. Absent, the agent cannot be a helper.

### 2. The setting `helpers`

An agent's settings gain `helpers`: the ids of the agents it may hand work to, at most 8. Each must be an agent of the same project with `about` set, and not the agent itself. Saving refuses any other, naming each.

Naming a helper lets the agent start runs that have the helper's tools, which may be tools the agent itself does not have. So the actor saving the settings must be one who may change the helper's settings too: a person whose grade may change both agents, or a key that may change agents. Otherwise saving is refused with `forbidden`, naming the helper. As built, the right to change agents is the project's whole: a person's role or a key's scope `agents:write` changes every agent of the project or none, so whoever may save an agent's settings may name any of its agents. The check is the existing one, and a finer right, when there is one, is asked here for each helper.

`helpers` needs `subagents: server`: a harness starts only copies of its own agent. Saving `helpers` with `harness` or `off` is refused, so a list never sits unused.

### 3. The tool

`subagent_run` gains an argument:

| Argument | Type | |
|---|---|---|
| `agent` | string, optional | The helper to hand the piece to, by name. Absent: the agent itself, as in RFC 0067 |

The argument's schema lists the names as an `enum`, and the tool's description gains a list of them, each with its `about`:

```
You may hand a piece to yourself or to one of these agents:
- Researcher: Reads web pages and help articles and answers with the facts and their sources.
- Checker: Checks figures and dates against the project's tools.
```

The names and lines are read when the run starts, from the helpers' current settings. An agent whose helpers are none is given the tool as in RFC 0067, with no `agent`.

A name the model gives as its harness shows it is matched as tool names are (`subagents::tool_named`). An agent no longer a helper, or paused, is refused with the reason as the tool's error.

### 4. What a helper's run is

A run of the helper, asked for as RFC 0067's subagent is, with these differences:

- **Its own settings:** the helper's instructions, model or tier, harness, level, hosts, tools, skills and time limit.
- **`tools` and `skills` narrow the helper's own,** each one the helper has. The parent's do not bound them: a helper is named to do what the parent cannot.
- **Its own limits:** it takes a place under the helper's `agent:<id>` limit, its profile's and the machine's, and counts toward the helper's `daily_budget_usd` and `runs_per_day`. The parent's labels pass to it (RFC 0041), so a label's budget holds both. Its cost is added to the parent's `tree_cost_usd`.
- **The parent's `max_subagents`** counts helpers' runs with its own.

What does not differ: it is marked `subagent`, its `parent_run_id` is the parent, it is given no `subagent_run`, the call waits for it as for any subagent (RFC 0067 section 3), and a later answer wakes the parent's agent.

### 5. Trust

- **Taint passes down.** A helper's task is written by the parent, so when the parent read outside content, the helper's task is outside content, as for any child run (`memory::passed_on`): the helper sends nothing unasked (RFC 0050), even with sending tools the parent does not have. As built and tested, its call of a sending tool waits for a person's approval, the proposal marked untrusted. A helper cannot be used to carry a stranger's instructions past the rule.
- **Taint passes up.** A helper that read outside content marks the parent untrusted when its answer is given, as in RFC 0067.
- **The grant is a person's.** Only an actor who may change the helper names it (section 2), and the setting is audited with every revision.

### 6. Records

- **Settings:** `about` and `helpers`, kept with each revision. No schema change: settings are kept as JSON.
- **API:** both in `Settings` and the SDKs. A run's `agent_id` is the helper's; its `parent_run_id` and `subagent` say whose subagent it is.
- **Audit:** `run.requested` for a helper's run names the parent, the parent's agent and `subagent: true`.
- **Console:** an agent's settings set `about`, and list the agents it may hand work to, each with its line. Its page shows its helpers and the agents it helps. A run's page shows each subagent's agent.

## Not in this RFC

- **Agents of another project.**
- **The server choosing the helper:** the model chooses, from each helper's line.
- **A helper's own helpers:** a subagent starts none, as in RFC 0067.
- **Briefs:** they stay the way a person hands a request to a team.

## What does not change

- An agent with no helpers works as in RFC 0067.
- An application asks for a child of any agent with `parent_run_id`, as before.

## Steps

1. **The server.** `about`, `helpers` and their checks; `agent` on `subagent_run`, the list in its description; the helper's run. Exit: an integration test in which a run hands a piece to a helper with a tool the parent lacks and gets its answer; one in which a tainted parent's helper is refused a sending call; one in which saving a helper the actor may not change is refused.
2. **The console, the SDKs and the guide.** The settings, the agent's page, a run's subagents with their agents; the Subagents guide page. Exit: a person sets a helper from the console and finds its run from the parent's page.
3. **Measured.** RFC 0067's five tasks, told to split, with a parent on Claude Opus 5.5 handing the pieces to a helper on Claude Haiku 5.5, beside the same parent handing them to itself; and the same tasks left to the model, to see whether helpers with a line each are chosen where a copy of itself was not. Compared on done, time and tokens, written here.

## Exit criteria

- An agent hands a piece to a named helper and receives its answer, in any harness the parent runs in.
- A helper's run has the helper's settings and limits, and its cost is in the parent's tree.
- A helper's run sends nothing unasked when its parent read outside content.
- Only an actor who may change a helper can name it.

## Decided

On 2026-12-16:

1. **The names are `about` and `helpers`.**
2. **Naming a helper needs an actor who may change both agents** (section 2).
3. **A helper's tools are its own,** narrowed by `tools`; the parent's do not bound them.
4. **The agent itself is always allowed,** as `agent` absent.
5. **No grade rule in this RFC.** Decision 2 holds; a grade's say can be added later.
6. **`helpers` needs `subagents: server`,** the default being the harness's own since RFC 0067 step 4.

## Step 3: measured

RFC 0067's five tasks, each with three independent pieces and one combined result, checked from the tool calls the runs made. The lead ran on Claude Opus 5.5 with the desk's tools and one helper, Reader, on Claude Sonnet 5.5 with the same harness and tools and the line "Looks up tickets, orders, deliveries, help articles and hours with the desk's tools, and answers with the facts it found." Each task ran twice for each harness, told to hand each piece to Reader; the lead handing them to copies of itself is RFC 0067's run on the same model.

| Harness | Subagents | Done | Subagents done | Median time | Median cost | Median tokens in |
|---|---|---|---|---|---|---|
| goose | copies of the lead | 10/10 | 30/30 | 19 s | $0.057 | 18,838 |
| goose | Reader | 10/10 | 30/30 | 15 s | $0.032 | 24,553 |
| OpenCode | copies of the lead | 10/10 | 30/30 | 19 s | $0.085 | 50,704 |
| OpenCode | Reader | 10/10 | 30/30 | 16 s | $0.038 | 57,087 |

Left to choose, with Reader and its line in the tool's description, the lead handed nothing to Reader or to itself in any of 20 trials: all were done, in about 10 seconds for under $0.02 each.

The first round of the told trials ran with Reader under the project's limit of 20 runs a day: 43 of its 60 runs were refused, `subagent_run` said why, and the lead did those pieces itself, so every task was still done. That round is set aside. The 60 trials kept cost $1.12. The scripts and every trial's result, that round included, are in [`bench/subagents`](../../bench/subagents/README.md).

What this shows:

- **The pieces cost what the helper's model costs.** Sonnet's price is half of Opus's, and a split task cost 44% less on goose and 55% less on OpenCode: what each helper's own start adds, its instructions and tools, and the lead's planning and combining on Opus, leave the saving close to the price's. The time fell by a fifth.
- **This does not show that a helper beats running the whole agent on the cheaper model;** on tasks this easy that would likely cost less again. A cheaper helper pays where the lead's own part needs the stronger model and the pieces do not. Its first reason is the other: a helper may hold tools, keys or a model the lead should not have.
- **The model does not reach for a helper unasked** on tasks this small, as it does not reach for a copy of itself (RFC 0067 step 4). An application that wants pieces handed to a helper says so in the agent's instructions or the task.
- **A helper's own limits hold** and are told to the lead, which goes on without it.

