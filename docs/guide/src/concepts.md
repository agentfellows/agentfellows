# Concepts

**Project.** Everything below belongs to one project. `fella init` makes the first, with an API key for your application.

**Member.** A person or an agent. Members belong to groups, so there is always someone an agent answers to.

**Agent.** A member with settings: its instructions, model, tools, daily budget and harness. Each change of the settings is a new revision.

**Harness.** The program that drives the model. `talk` only talks and uses tools, with no sandbox. `pi`, `opencode`, `claude-code` and `kodelet` work in a sandbox, with files and a shell.

**Provider profile.** Where a model is, and which variable holds the key to it.

**Run.** One piece of work by one agent: a task in, an answer out. It is `queued`, `running`, then `ended`, with an outcome such as `done`, `error`, `budget` or `stopped`. A run that a limit forbids ends `refused`, saying why.

**Wake.** A reason for an agent to work that is not a direct request: a schedule, a signal, a person's answer. Wakes that arrive together become one run.

**Tool.** Something an agent may call: your own webhook, a service's action, or an MCP server's. An agent has only the tools its settings name.

**Proposal.** A call that waits for a person. It is done only if they approve it.

**Label.** A word on a run, such as `thread:42`. Runs with the same `thread:` label are one conversation: each is given what was said before.
