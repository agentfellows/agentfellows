# The console

The pages `fella-server` serves at `/`, for a project's people: what needs them now, and how the project is. Designed in [RFC 0060](../control-plane/docs/rfcs/0060-a-console-in-the-server.md).

They use the server's API, `/v1`, as any client does, with a person's session from their passkey. The server builds these files into its program, so it needs nothing beside it, and each release's pages match its API.

## The first person

```sh
fella-server invite "Ada"
```

It prints a link, `ORIGIN/join#INVITE`, to open once within 24 hours. The page makes a passkey on the device, and shows ten recovery codes once. After that, Ada signs in at `ORIGIN/sign-in` with the passkey, or with one of the codes.

A signed-in person invites others from the People page.

## Pages

| Path | What it shows |
|---|---|
| `/join` | Joining with an invite |
| `/sign-in` | Signing in with a passkey or a recovery code |
| `/` | The overview: runs going, approvals waiting, open escalations; how it is going over 7 or 30 days, charts of spend, runs, decisions and run time from `/v1/insights` with sentences for what stands out; recent runs, budgets and the server's parts |
| `/runs` | The runs, newest first, by state |
| `/runs/ID` | One run: its facts, what it does as it happens (its text, tool calls and approvals, from `/v1/runs/{id}/ag-ui`), its answer, the runs it started with each subagent marked and a helper's agent named, its state and cost, and a button to stop it |
| `/approvals` | What waits for a person's decision, each approved or declined with the session or the passkey its tool asks for, and what was decided lately |
| `/agents` | The project's agents and their status |
| `/agents/ID` | One agent: its settings, its instructions, its helpers and the agents it helps, its runs and revisions; paused, resumed, given a task to start a run, or an earlier revision restored |
| `/agents/ID/settings` | Its settings edited: instructions, what it runs on (a tier, or a profile and a model), harness and effort, who runs its subagents and how many at once, its line for other agents and the agents it may hand work to, tools, skills (each with its version and source, an untrusted plugin's marked, and any it names that the library does not hold kept), hosts and limits; saved as its next revision, every problem named at once |
| `/files` | The project's files: a folder's folders and files, a folder made or a file added there, its shares changed or taken away and those it takes from above, and whether it is restricted. The first time, where the files are kept is chosen: a bucket, its address, name, folder, region and key given there, or a folder connection. At the top folder, where they are kept, and choosing another place |
| `/files/view?path=PATH` | One file: a text file's words edited and saved, its earlier copies shown or put back, and moving it |
| `/memory` | The project's notes every run is given, how many tokens of memory each run is given, and the records shared with the project or a group, searched or forgotten; each agent's memory linked |
| `/memory/agents/ID` | One agent's records, searched by words and kind; each opened to see its versions and other agents' records like it, marked trusted or untrusted, shared with its group or the project, or forgotten. Its core notes, and a record written into it |
| `/tools` | The tool catalog: each tool, its kind, how its calls are approved and whether it sends or reaches outside. The MCP servers: each signed in to, its tools listed again or switched on and off (a tool that writes or deletes is switched on needing approval), or removed; a server added at an address, then signed in to, or as a program on this machine with the folders it may read and change; at `/tools?plugin=P&server=S`, a plugin's waiting server, its address or command the plugin's and its secrets asked for |
| `/tools/new` | A webhook tool added: its name, what it does, its address, its arguments' schema, and whether a person approves each call |
| `/tools/NAME` | One tool changed: a webhook tool's description, address and schema, and for any tool its approval, how long an approval waits and what it does outside; how its calls are decided, lowered to any signed-in person with the person's passkey; or removed from the catalog |
| `/skills` | The skill library: each skill's name, description, version, files, where it came from (a plugin, marked when untrusted, or the note its saver gave), when it changed and the agents whose settings name it, filtered by name and by plugin. The skills still in the project's files under `Skills/` that the library does not hold, with the agents that name each |
| `/skills/NAME` | One skill: its `SKILL.md`, front matter apart and the rest drawn as Markdown, or any other of its files as text; its details and the agents that name it; its versions newest first, each with its time and source, an earlier one opened in place; a version where it was removed marked so. For an admin, removed while no agent names it, or changed |
| `/skills?add` | A skill added, for an admin: its name, `SKILL.md` written in a text box, and any other files chosen one by one or as a folder, checked against the library's limits before it is sent; a name the library holds already is refused with a link to it |
| `/skills/NAME/change` | A saved skill changed from its current version, every file but one the server will not give as text filled in; a save over a version someone made since is refused with a link to the newer one, and the form keeps what was written |
| `/plugins` | The Skills page's second tab: each installed plugin with its pack, version, source, whether it is trusted, its skills, its MCP servers waiting for a person and when it changed |
| `/plugins?install` | A plugin installed, for an admin: from a Git repository at a tag, branch or commit (its pack's folder, or folders of skills), or an archive over HTTPS with its fingerprint; planned, then applied on the plan page |
| `/plugins/NAME` | One plugin: its skills, its MCP servers (each added, or for an admin a link to add it on the Tools page, filled from the plugin), a scan of its files, and its details. For an admin: check for an update, update to another release, trust, and plan its removal, each through the plan page. The plan page shows each skill and MCP server new, changed or removed, the scan's findings with their files and lines, whether it will be trusted and when the plan expires; Apply sends its fingerprint, a plan the source changed under is replaced by the new one, and an expired or used one is planned again |
| `/connections` | The connections: each built-in connector set up under a name, its kind, and whether it is ready, needs a key, a setting or a sign-in, or its sign-in stopped working; a connector set up again under a name of its own, such as a second account. The project's own services, each with the version in use and any waiting |
| `/connections/services/new` | A service added (RFC 0070): the service's domain, its description found in the APIs.guru directory, or an OpenAPI description chosen as a JSON file, drafted by the server and shown, its actions with their levels and marks, the hosts its key goes to, what to check and its files; then saved, to wait for an admin |
| `/connections/services/NAME` | One of the project's own services at a version (`?version=N`): its actions, hosts, notes and files, who saved and approved it and its digest, its versions. An admin approves a version newer than the one in use, after a recent sign-in, or removes the service; its files changed and saved as the next version |
| `/connections/NAME` | One connection: its keys given (never shown again), checked against the service or removed, or its sign-in on the service's own page and what it needs made after; its actions switched on into the catalog or off; its settings; its limits on calls, a run's and a day's; the actions the project's applications may call; removed when it was added |
| `/budgets` | Budgets: what the project, a member, a group or runs with a label may spend in a UTC day, week or month, each spent against its limit since its period began, set or removed. Limits on runs at once under the project, an agent or a provider profile, with how many run now, each changed or removed |
| `/audit` | The audit log, newest first, searched by words, area, who and when, a page at a time; and the chain verified from its first event |
| `/people` | The project's people, invited (the link shown once) and removed; the person's own sessions, each ended |


## The look

A sidebar of the pages, and each page a title over panels. Light or dark as the person picks at the foot of the sidebar, or as their device is set; the choice is kept in the browser. On a narrow screen the sidebar becomes a bar of icons across the top, and tables scroll sideways.

Two kinds of color, kept apart:

- **The brand's,** for interaction: violet `#8B5CF6` for where you are and what is chosen; lime `#C4F82A` for an action (the main button) and for what waits for a person (the count beside Approvals, the dot by the Overview's waiting figures).
- **The data's,** quieter and less saturated, for charts and names: muted violet `#8270B5`, slate blue `#647D96`, muted lavender `#A39BBF`, sage green `#598D77` (done, approved), muted amber `#B39A62` (budget) and dusty rose `#B76B7A` (error, declined).

## Settings

- `FELLA_CONSOLE=off` stops serving the pages.
- `FELLA_PASSKEY_ORIGINS` and `FELLA_PASSKEY_DOMAIN` let people use the same passkeys here and on an application's pages at another address.

## Files

Plain JavaScript modules, with no framework and no build step:

- `index.html`, `style.css`, `mark.svg`
- `app.js`: reads the address and draws its page
- `dom.js`: building elements, the parts every page shares (a page's head, a panel, a state, a name with its initial, the icons), and the words for money, times and errors
- `pages.js`: joining, signing in and the overview
- `insights.js`: the overview's charts and sentences
- `runs.js`: the runs, and one run followed live
- `approvals.js`: deciding approvals
- `agents.js`: the agents, paused, resumed and given tasks, revisions restored
- `agent-settings.js`: an agent's settings, edited
- `tools.js`: the tool catalog and MCP servers
- `skills.js`: the skill library and a skill's page (control-plane RFC 0064)
- `skill-edit.js`: adding, changing, removing and moving skills to the library (control-plane RFC 0064)
- `plugins.js`: the plugins, a plugin's page, installing and the plan page (control-plane RFC 0064)
- `memory.js`: the project's notes and shared memory, and each agent's records and core notes
- `files.js`: files, folders, their sharing and a text file's earlier copies
- `budgets.js`: budgets, and limits on runs at once
- `connections.js`: connections, their keys, settings, limits and what applications may call
- `audit.js`: the audit log, searched and verified
- `people.js`: people and sessions
- `api.js`: the client of `/v1`, holding the session
- `passkeys.js`: the browser's half of a passkey ceremony, the SDK's `passkeys.ts` as JavaScript

The types in their comments are checked:

```sh
npx -p typescript@7.0.2 tsc -p console
```

The server serves each file with a policy that allows its own scripts, styles and `/v1`, and nothing else: no inline script, nothing from another site, never inside another site's frame.
