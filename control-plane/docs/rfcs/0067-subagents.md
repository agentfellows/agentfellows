# RFC 0067: Subagents

**Status:** Accepted, 2026-12-16, every question answered as recommended, with an agent's choice between the server's subagents and its harness's own (section 5). Builds on [RFC 0041](0041-child-runs.md) (child runs), [RFC 0043](0043-a-runs-own-tools-and-skills.md) (a run's own tools and skills), [RFC 0045](0045-a-child-starts-its-own-conversation.md) (a child starts its own conversation) and [RFC 0026](0026-the-harnesses-agents-run-in.md) (the harnesses agents run in). Needs one change in agent-workspace, in an RFC of its own there.

## In one paragraph

An agent that splits its task today does it with its harness's own subagent tool, when the harness has one and its level allows it. Claude Code, OpenCode and goose each have one; pi and Kodelet do not offer one. A subagent of the harness's own runs inside the run's sandbox, on the run's budget, and its calls are recorded as the run's own: a person cannot tell which piece of work made them. Child runs (RFC 0041) are runs of their own, with their own record, tools and cost, but only an application can ask for one. This RFC gives an agent a tool of the server's, `subagent_run`, that starts a child run of the same agent with a task and, if it asks, fewer tools, waits for it, and gives back its answer as the tool's result. It works the same on every harness, local models included. An agent's setting `subagents` chooses between it, the harness's own subagent tool, and none: `server` by default.

## Words used here

- **Harness:** the agent program in the sandbox, such as Claude Code, OpenCode, pi, Kodelet or goose.
- **Subagent:** a piece of an agent's task done with its own context, whose answer comes back to the agent that asked for it.
- **Parent and child:** the run that asks for a subagent, and the run that does it (RFC 0041).
- **Level:** an agent's `builtins`: `none`, `files`, `guarded` or `shell` (RFC 0026, RFC 0066).

## Why

- **A subagent of the harness's own is not on record.** Its model requests and tool calls are the run's. The run's page shows one stream of calls, with no mark of which subagent made each, what it was asked or what it answered.
- **It shares everything with its parent.** The same sandbox, the same tools, the same budget. A lead that wants a piece done with web search alone cannot narrow it.
- **The harnesses differ.** Which one an agent has, and at which level, decides whether it can split its work:

  | Harness | Its subagent tool | On at |
  |---|---|---|
  | Claude Code | `Task` | `guarded`, `shell` |
  | OpenCode | `task` | `files`, `guarded`, `shell` |
  | goose | `summon` | `shell` |
  | Kodelet | none allowed | |
  | pi | none | |

- **Local models are left out.** An agent on pi, or on goose below `shell`, has no way to split a task, and small models are where a fresh, short context helps most.
- **Child runs already do the work.** A child has its parent, its parent's labels and budgets, its own tools and skills (RFC 0043), a fresh context (RFC 0045), a cost added to its parent's tree, and is stopped when its parent is. Only the way to ask for one is missing for the agent itself.

## How others do it

- **Claude Code:** a `Task` tool starts a subagent with its own context window, its own instructions and a narrower set of tools, defined in the project's `.claude/agents`; the subagent's last message is the tool's result.
- **OpenCode:** a `task` tool starts one of the configured subagents, each with its own prompt, model and permissions.
- **goose:** `summon` hands a task to a subagent, from a recipe or written on the spot, inside the same process.
- **OpenAI's Agents SDK:** an agent may be given another agent as a tool, which answers its caller, or hand the conversation off to it.

Each runs the subagent in the same process as its parent, on the parent's account. A server that runs agents for others keeps each piece as a run of its own, with the record and the limits a run has.

## The design

### 1. `subagent_run`, a tool of the server's

A library tool, as `memory_remember` and `knowledge_search` are, done by the gateway. An agent whose `subagents` is `server` (section 5) is given it with no step of its own. Its arguments:

- `task`: what the subagent is to do, as a run's task.
- `tools`: optional, the names of tools it may call, each one the parent run has. Absent, it has the parent's tools, less `subagent_run`.
- `skills`: optional, the same for skills.

The server starts a child run of the same agent, under the parent run, with the task, the tools and the skills, at the agent's level. A child is refused a tool or skill its parent does not have.

### 2. The call waits for the answer

The call is held until the child ends, as a command is held for a person (RFC 0066), for 10 minutes or the parent's time left, whichever is shorter. The result is the child's outcome and its answer, cut to 16 KB:

```json
{ "run_id": "…", "outcome": "done", "answer": "Three sources: …" }
```

A child that is still running when the wait ends goes on. The call answers with its id and says the answer comes later; when the child ends, its parent's agent is woken with it, as RFC 0041 wakes a parent. A child whose answer was given in the call wakes no one.

A harness may make several calls at once. Each child runs in a sandbox of its own, and the calls wait side by side.

### 3. What a subagent starts with

A child starts as RFC 0045 has it: the agent's instructions, its notes and memory, and the task, with no conversation and nothing of its parent's context. Files do not pass between sandboxes. What a subagent hands back is its answer, or a file it saves to the project's files with `knowledge_save`, which its parent can read.

### 4. Limits

- **One level deep.** A child is never given `subagent_run`.
- **At most three at once** under one run, a setting of the agent's, `max_subagents`, from 0 to 10. A call past it is refused at once with the reason, so the model can wait for one to end.
- **A child takes its parent's place.** A parent waits on its children, so a child counted under the agent's or the profile's `max_concurrent` could wait for a place its parent holds. Children started by `subagent_run` are admitted without a place of their own; `max_subagents` bounds them instead. The project's budgets and the parent's labels hold them as they hold any child, and their cost is in the parent's tree.
- **Stopping the parent stops its children** (RFC 0041).

### 5. Which subagents an agent uses

An agent's setting `subagents` takes one of three values:

| Value | The agent has | Its subagents |
|---|---|---|
| `server`, the default | `subagent_run`; its harness's own subagent tool off at every level | Runs of their own, as sections 1 to 4 have them |
| `harness` | Its harness's own subagent tool, at every level; no `subagent_run` | Inside the run, as the harness has them |
| `off` | Neither | None |

With `harness`, a subagent shares its parent's sandbox, tools and budget, and its calls are recorded as its parent run's, as today. It has the built-in tools of the agent's level and no more: at `guarded` its commands are checked as its parent's are. `max_subagents` does not hold it; the run's budget and time do.

`harness` is taken for Claude Code (`Task`), OpenCode (`task`) and goose (`summon`). It is refused for pi, which has no subagent tool, and for a harness that cannot keep its subagent to the agent's level; step 2 says which. Kodelet takes it if its subagent tool keeps to the level, and is refused otherwise.

Changing `subagents` is a new revision of the agent's settings, recorded as any change is.

### 6. In the console and the API

A run's page lists the subagents it started, each with its task, outcome, cost and a link to its own page. A child's page already links its parent, and the list of runs already takes `parent_run_id`, which lists a run's children. The audit chain records `tool.called` for `subagent_run` with its sizes, as for any call, and the child's `run.requested` names its parent.

## Not in this RFC

- **A subagent of another agent.** Handing work to another agent of the project is briefs' (RFC 0025) or an application's child run.
- **Subagents of their own kind,** with instructions or a model of their own beside the agent's. `tools` and `skills` narrow a child; a different role is a different agent.
- **Sharing a sandbox** between parent and child.

## What does not change

- An application still asks for child runs with `parent_run_id`, as RFC 0041 has it.
- A child run's record, wake, labels, budgets and stop are RFC 0041's.
- An agent whose `subagents` is `harness` runs as an agent does today, its harness's own subagent tool on at every level.

## Steps

1. **The tool and the wait.** `subagent_run` in the library, the child run, the held call, the wake when the wait ends first, one level deep, `max_subagents`, admission on the parent's place. Exit: an agent on goose at `none`, on a local model, hands two pieces of a task to subagents at once and answers from both; the run's record shows two children with their own tool calls.
2. **The setting `subagents`,** in the server and in agent-workspace (its own RFC there): `server` turns Claude Code's `Task`, OpenCode's `task` and goose's `summon` off at every level; `harness` turns them on at every level, kept to the level's built-in tools, and is refused where it cannot be; each harness's own timeout for a tool call above the wait. Exit: agent-workspace's image tests list the harness's subagent tool with `harness` and not with `server` or `off`, at each level; a Claude Code subagent at `guarded` has its commands checked.
3. **The console, the API and the guide:** the subagents on a run's page, `subagents` and `max_subagents` in an agent's settings, the SDKs, and a guide page, Subagents, under Agents. Exit: a person finds each subagent of a run from its page.
4. **Measured.** Five tasks that split into pieces, such as reading three pages and writing one summary, run with `subagents` set to `server`, `harness` and `off`, on goose with a local model, and with `server` and `off` on pi, compared on done, cost and time, written into this RFC.

## Exit criteria

- An agent on any harness, at any level, can hand a piece of its task to a subagent and receive its answer in the same run.
- Each subagent is a run with its own page, tool calls and cost, under its parent.
- A subagent has only the tools its parent gave it.
- With `server`, the default, no agent runs a subagent that is not a run.
- An agent set to `harness` uses its harness's own subagents, kept to its level.

## Decided

On 2026-12-16, every question as recommended:

1. **The same agent only.** Another agent's work goes through briefs or an application.
2. **The harness's own subagent tool is off unless chosen.** An agent chooses with `subagents` (section 5): `server` by default, `harness` or `off`. The changelog names what `server` changes for an OpenCode agent at `files` or above and a Claude Code agent at `guarded` or `shell`, whose own tools it turns off.
3. **The call waits** 10 minutes or the parent's time left, whichever is shorter, then the wake.
4. **Children on their parent's place,** bounded by `max_subagents`, 3 by default.
5. **One level deep.**
