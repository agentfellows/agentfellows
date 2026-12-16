# RFC 0067: Subagents

**Status:** Proposed, 2026-12-16. Builds on [RFC 0041](0041-child-runs.md) (child runs), [RFC 0043](0043-a-runs-own-tools-and-skills.md) (a run's own tools and skills), [RFC 0045](0045-a-child-starts-its-own-conversation.md) (a child starts its own conversation) and [RFC 0026](0026-the-harnesses-agents-run-in.md) (the harnesses agents run in). Needs one change in agent-workspace, in an RFC of its own there.

## In one paragraph

An agent that splits its task today does it with its harness's own subagent tool, when the harness has one and its level allows it. Claude Code, OpenCode and goose each have one; pi and Kodelet do not offer one. A subagent of the harness's own runs inside the run's sandbox, on the run's budget, and its calls are recorded as the run's own: a person cannot tell which piece of work made them. Child runs (RFC 0041) are runs of their own, with their own record, tools and cost, but only an application can ask for one. This RFC gives an agent a tool of the server's, `subagent_run`, that starts a child run of the same agent with a task and, if it asks, fewer tools, waits for it, and gives back its answer as the tool's result. It works the same on every harness, local models included. The harnesses' own subagent tools are turned off at every level but `shell`.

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

A library tool, as `memory_remember` and `knowledge_search` are: a project gives it to an agent by name, and the gateway does it. Its arguments:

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

### 5. The harnesses' own subagent tools are off below `shell`

At `none`, `files` and `guarded`, agent-workspace turns off Claude Code's `Task` and OpenCode's `task`, as it already does goose's `summon`. Every subagent at those levels is then a run on record. At `shell` an agent has every built-in tool its harness has, these included.

### 6. In the console and the API

A run's page lists the subagents it started, each with its task, outcome, cost and a link to its own page. A child's page already links its parent, and the list of runs already takes `parent_run_id`, which lists a run's children. The audit chain records `tool.called` for `subagent_run` with its sizes, as for any call, and the child's `run.requested` names its parent.

## Not in this RFC

- **A subagent of another agent.** Handing work to another agent of the project is briefs' (RFC 0025) or an application's child run.
- **Subagents of their own kind,** with instructions or a model of their own beside the agent's. `tools` and `skills` narrow a child; a different role is a different agent.
- **Sharing a sandbox** between parent and child.

## What does not change

- An application still asks for child runs with `parent_run_id`, as RFC 0041 has it.
- A child run's record, wake, labels, budgets and stop are RFC 0041's.
- An agent not given `subagent_run` runs as before, apart from section 5.

## Steps

1. **The tool and the wait.** `subagent_run` in the library, the child run, the held call, the wake when the wait ends first, one level deep, `max_subagents`, admission on the parent's place. Exit: an agent on goose at `none`, on a local model, hands two pieces of a task to subagents at once and answers from both; the run's record shows two children with their own tool calls.
2. **The harnesses' own tools off,** in agent-workspace (its own RFC there): Claude Code's `Task` at `guarded`, OpenCode's `task` at `files` and `guarded`; each harness's own timeout for a tool call above the wait. Exit: agent-workspace's image tests list neither tool below `shell`.
3. **The console, the API and the guide:** the subagents on a run's page, `max_subagents` in an agent's settings, the SDKs, and a guide page, Subagents, under Agents. Exit: a person finds each subagent of a run from its page.
4. **Measured.** Five tasks that split into pieces, such as reading three pages and writing one summary, run with and without `subagent_run` on goose and pi with the same local model, compared on done, cost and time, written into this RFC.

## Exit criteria

- An agent on any harness, at any level, can hand a piece of its task to a subagent and receive its answer in the same run.
- Each subagent is a run with its own page, tool calls and cost, under its parent.
- A subagent has only the tools its parent gave it.
- No agent below `shell` runs a subagent that is not a run.

## Questions

1. **The same agent only?** Recommended: yes. Another agent's work goes through briefs or an application.
2. **Native subagent tools off below `shell`?** Recommended: yes, so every subagent at those levels is on record. It changes what an OpenCode agent at `files` and a Claude Code agent at `guarded` can do; the changelog names it.
3. **How long the call waits.** Recommended: 10 minutes or the parent's time left, as for a held command, then the wake.
4. **Places.** Recommended: children on their parent's place, bounded by `max_subagents`, 3 by default.
5. **Depth.** Recommended: one level.
