# Core concepts

AgentFellows is built from a handful of ideas, and the rest of the guide uses them often. Each one has a short explanation below, in the order you'll usually meet them. The [glossary](glossary.md) defines every other word the guide and the API use.

**Project.** Everything below belongs to a project. `fella init` makes the first one, with an API key for your application.

**Member.** A person or an agent. Members belong to groups, and groups decide who an agent answers to.

**Agent.** A member with settings: its instructions, model, tools, daily budget and harness. Each change to the settings makes a new revision.

**Harness.** The program that drives the model. `pi`, `opencode`, `claude-code`, `kodelet` and `goose` work in a sandbox with files and a shell. `talk` uses tools and runs without a sandbox.

**Provider profile.** The address of a model, together with the name of the variable that holds its key.

**Run.** One piece of work by one agent, from a task to an answer. Its state is `queued`, `running` or `ended`. An ended run has an outcome, such as `done`, `failed`, `budget_exceeded` or `cancelled`. A run that a limit rules out ends as `blocked`, together with the reason.

**Label.** A word on a run, such as `thread:42`. Runs with the same `thread:` label form one conversation, and each run receives what was said before.

**Wake.** Something that starts an agent's work, such as a schedule, a signal or a person's answer. Wakes that arrive together merge into one run.

**Tool.** Something an agent can call: your own webhook, an action on a service or an MCP server's tool. An agent's settings list its tools.

**Approval.** A tool call that waits for a person. The server makes the call once they approve it.
