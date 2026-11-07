# RFCs

Designs still being decided. Once decided, the decisions move into ADRs.

| # | Proposal | Status |
|---|---|---|
| [0001](0001-server-and-api.md) | The server, its model and its API: projects, the organisation framework, agents, holds, runs, proposals, escalation policies, templates, `/v1` | Accepted |
| [0002](0002-connectors-and-the-broker.md) | Connectors and the broker: manifests, connector actions as tools, `fella-broker`, keys per project, grants per run | Accepted |
| [0003](0003-the-typescript-sdk-and-the-demo-app.md) | The TypeScript SDK, `@agentfellows/sdk`, and the demo app built with it: an agent, web search, webhook tools, a proposal decided with a passkey | Accepted, built |
| [0004](0004-escalation-policies.md) | Escalation policies: stuck work raised once, stepped through targets and repeats, agents woken through agent-shift and people told through agent-herald inside the server | Accepted, built |
| [0005](0005-the-event-webhook.md) | The event webhook: the project's audit chain delivered to the application as it grows, signed, in order, sent again until taken | Accepted, built |
| [0006](0006-wake-hours-caps-and-schedules.md) | Wake hours, wake caps, schedules and the shift hook: woken work within a project's hours and caps, schedules that wake agents, and the application asked at shift time what its runs are | Accepted, built |
| [0007](0007-an-applications-notices.md) | An application's notices: the application tells the project's people of its own things through the server's agent-herald, clears them by key, and each person lists their notices and sets their quiet hours and digest time | Accepted, built |
| [0008](0008-reading-the-project.md) | Reading the project: an application's events in the audit chain, searching the chain, listing shifts and wakes, the prompt a run was given, and the health of the server's parts | Accepted, built |
| [0009](0009-connections-application-calls-and-provider-keys.md) | Connections, application calls and provider keys: a connector set up more than once, an application calling an action with its key, GitHub built in, and model providers' keys handed by the broker to one program | Accepted |
| [0010](0010-sessions-for-a-persons-devices.md) | Sessions for a person's devices: a passkey session issues a named session to one of the person's own devices, limited to reading and acknowledging, listed and ended; passkey sessions renewed while used | Accepted, built |
| [0011](0011-deciding-with-or-without-a-passkey.md) | Deciding with or without a passkey: each tool that needs approval decided by a passkey, the default, or by any of the person's sessions; lowered only by a passkey ceremony; a confirm ceremony for an application's own actions | Accepted, built |
| [0012](0012-web-search-with-the-model-providers-key.md) | Web search with the model provider's key: DeepSeek's or Anthropic's own search before Brave's, and a setting, `engine`, to choose | Accepted, built |
| [0013](0013-connectors-as-data.md) | Connectors as data: a manifest file per connector run by one engine in the broker, sign-in as a catalogue of providers with OAuth, MCP servers as connectors, a level and a policy per action, a catalogue, OpenAPI import, tests by recording | Accepted |
| [0014](0014-conversations.md) | Conversations: a run continuing a thread is given its recent exchanges verbatim before its task, memory keeping to notes; summaries and core notes later | Accepted |
| [0015](0015-runs-as-ag-ui-events.md) | Runs as AG-UI events: lifecycle, the gateway's tool calls, the harness's text and proposals, keyed, from what the server holds | Accepted |
| [0016](0016-a-connections-upkeep.md) | A connection's upkeep: a sign-in that stopped working told of once and listed until signed in again; a project's limits on a connection's calls, a run's and a day's, MCP servers too; a sign-in that chooses a place, such as Google's picker choosing a Drive folder | Accepted, built |
| [0017](0017-a-connection-signed-in-with-another.md) | A connection signed in with another: a connection using the keys of another of its connector, its settings and tools its own, and making its place, such as a Drive folder inside another, without signing in again | Accepted, built |
| [0018](0018-mcp-servers-that-are-programs.md) | MCP servers that are programs: a command spoken to over its input and output, started by the broker under a macOS sandbox profile that keeps the keys, the socket and this machine out of reach | Accepted, built |
| [0019](0019-files-a-service-makes.md) | Files a service makes: an action whose answer is a file, audio or images, saved by the broker into a folder the connection names, the agent answered where it is; a key with a prefix; ElevenLabs and fal.ai; step 2 into a Drive folder | Accepted, built |
| [0020](0020-a-projects-knowledge.md) | A project's knowledge: a folder of Markdown files in Google Drive or on the machine, indexed by the server, searched, read and added to by agents through four tools within the areas they are given, the place asked what changed only when an agent searches | Accepted, steps 1 and 2 built |
