# Main ideas

The [glossary](glossary.md) defines every other word the guide and the API use.

**Project.** Everything below belongs to a project. `fella init` makes the first one, with an API key for your application.

**Member.** A person or an agent. Members belong to groups, which set who an agent answers to.

**Agent.** A member with settings: its instructions, model, tools, daily budget and harness. Each change to the settings makes a new revision.

**Harness.** The program that drives the model. `pi`, `opencode`, `claude-code`, `kodelet` and `goose` work in a sandbox with files and a shell. `talk` uses tools and runs without a sandbox.

**Provider profile.** The address of a model and the variable that holds its key.

**Run.** One piece of work by one agent, from a task to an answer. Its state is `queued`, `running` or `ended`. An ended run has an outcome, such as `done`, `failed`, `budget_exceeded` or `cancelled`. A run that a limit forbids ends as `blocked`, with the reason.

**Wake.** Something that starts an agent's work, such as a schedule, a signal or a person's answer. Wakes that arrive together become one run.

**Tool.** Something an agent can call: your own webhook, an action on a service or an MCP server's tool. An agent's settings list its tools.

**Approval.** A tool call that waits for a person. The server makes the call when they approve it.

**Label.** A word on a run, such as `thread:42`. Runs with the same `thread:` label are one conversation, and each one receives what was said before.
