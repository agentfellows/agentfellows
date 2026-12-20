# Glossary

These are the words the guide and the API use, with a short meaning for each. [Core concepts](concepts.md) shows how the main ones fit together.

| Term | Meaning |
|---|---|
| **Agent** | A [member](people-and-teams.md) with settings: instructions, a model, tools, skills, a daily budget and a harness. See [Sandboxed agents](agents.md) |
| **API key** | What your application sends as `Authorization: Bearer af_...`. It belongs to one project and carries scopes. See [Access control](keys-and-passkeys.md#make-an-api-key) |
| **Approval** | A tool call that waits for a person's decision. The server makes the call once they approve. See [Approvals](approvals.md) |
| **Audit chain** | Every change in the project, recorded as events that each hold the hash of the one before, so any changed event can be found. See [Audit trail](audit-log.md) |
| **Brief** | A request that a lead agent plans and up to 8 member agents carry out, ending in a proposal for a person. See [Rooms & briefs](rooms-and-briefs.md#hand-a-piece-of-work-to-a-team) |
| **Budget** | The most a project, a group, a member or a label can spend in a day, week or month. See [Budgets](budgets.md) |
| **Concurrency limit** | The most runs that can go at once under a key, such as one agent, one profile or the whole server. See [Concurrent runs](runs-at-once.md#limit-how-many-run-at-once) |
| **Connection** | A connector set up under a name, with its keys and settings, such as `github` or `support-mail`. Its actions are tools named `<connection>.<action>`. See [Credential broker](credentials.md) |
| **Connector** | A built-in kind of outside service the server can call, such as `web`, `github` or `bluesky` |
| **Credential broker** | `fella-broker`, the only program that reads keys to outside services, so agents never see them. See [Credential broker](credentials.md) |
| **Escalation** | Stuck work that is stepped through the project's policy, by waking an agent or telling a person. See [Notifications](notifications.md#escalate-stuck-work) |
| **Grade** | What an agent's settings can use: its level, the most it can spend a day, and which models |
| **Group** | A team in the organisation. Groups decide who an agent reports to, and budgets and holds can apply to one |
| **Guardrail policy** | The project's rules for tool calls: which calls need a person's approval, and which are stopped. See [Approvals](approvals.md#check-tool-calls-with-rules) |
| **Harness** | The program that drives the model in a run, such as `pi`, `claude-code` or `talk`. See [Choose a harness](agents.md#choose-a-harness) |
| **Hold** | A stop on new work: `stop_all` (the kill switch, which also stops every run going), `draining` (the project, while an update drains it) or `paused` (one group and its subgroups). See [Stop everything](runs-at-once.md#stop-everything-at-once) |
| **Idempotency key** | A value sent with a request that creates something, so that a retry does the work only once. See [Retry safely](sdk.md#retry-safely) |
| **Label** | A word on a run, such as `thread:42` or `release:2.4`, for lists, budgets and conversations |
| **Lane** | Runs on one lane go one at a time, and an agent's different lanes go side by side. See [Keep related runs in order with lanes](runs-at-once.md#keep-related-runs-in-order-with-lanes) |
| **Member** | A person or an agent in the project's organisation, with a group, a role, a grade and a manager. See [People & teams](people-and-teams.md) |
| **Memory** | What an agent keeps between runs, and what is shared across the project. See [Memory](memory.md) |
| **Notification** | A message to the project's people, shown in their feed and sent where they chose. See [Notifications](notifications.md) |
| **Outcome** | How an ended run ended: `done`, `failed`, `cancelled`, `blocked` (stopped before starting), `guardrail` (a rule stopped it), `budget_exceeded`, `timed_out` or `interrupted` (its session was lost). See [Following a run](agents.md#follow-a-run) |
| **Passkey** | How a person signs in and confirms a decision, using their device instead of a password. See [Access control](keys-and-passkeys.md) |
| **Person** | Someone who signs in to the console or your application with a passkey, with a role: admin, operator or viewer |
| **Plugin** | A Tuff pack installed into the project, which brings skills and MCP servers. See [Tuff](tuff.md) |
| **Pre-flight** | The checks before a run starts: holds, budgets, the agent's status and its limits. A run that fails them ends as `blocked` |
| **Project** | Everything else belongs to one: members, agents, keys, runs and settings. `fella init` makes the first |
| **Provider profile** | Where a model is served, and the variable that holds its key |
| **Revision** | One saved version of an agent's settings. Each change makes the next one, and an earlier one can be restored |
| **Role** | A job in the organisation, such as `writer`, with the tools an agent in it starts with |
| **Room** | A conversation between a person and agents. See [Rooms](rooms-and-briefs.md#talk-with-agents-in-a-room) |
| **Run** | One task by one agent: `queued`, `running`, then `ended` with an outcome and the agent's answer |
| **Sandbox** | The isolated container a run's harness works in, from [Agent Workspace](workspace/introduction.md) |
| **Sandbox host** | A machine that runs sandboxes for the server. See [Sandbox hosts](sandbox-hosts.md) |
| **Schedule** | Wakes an agent on a repeating schedule, such as every weekday at 9. See [Run on a schedule](durable-runs.md#run-on-a-schedule) |
| **Scope** | One permission an API key carries, such as `runs:start` or `audit:read` |
| **Session** | What a signed-in person's requests carry, `fs_...`, in place of an API key |
| **Shift** | The run that handles one or more wakes that arrived together for an agent |
| **Signal** | A message with a key that ends a wait. See [Wait for a signal](durable-runs.md#wait-for-a-signal) |
| **Skill** | A folder of instructions for one kind of task, with a `SKILL.md`, that an agent can load. See [Skills](skills.md) |
| **Tier** | A numbered model slot, 0 to 5, that the project maps to a model, so agents can name a tier in place of a model |
| **Timer** | Wakes an agent once, at a set time. See [Run once, at a set time](durable-runs.md#run-once-at-a-set-time) |
| **Tool** | Something an agent can call: your application's webhook, a connection's action or an MCP server's tool. See [Tools & MCP](tools.md) |
| **Wait** | Wakes an agent when a signal with its key arrives, or when its timeout comes first |
| **Wake** | A request to start an agent's work, from your application, a schedule, a timer or a signal. The same key twice starts it once. See [Durable runs](durable-runs.md) |
| **Webhook secret** | The project's secret that signs what the server sends your application. See [Check a webhook](sdk.md#check-a-webhook) |
