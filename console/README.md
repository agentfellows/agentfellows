# The console

These are the pages `fella-server` serves at `/`, for a project's people. They show what needs attention now and how the project is doing. Designed in [RFC 0060](../control-plane/docs/rfcs/0060-a-console-in-the-server.md).

They use the server's API, `/v1`, as any client does, with a person's session from their passkey. The server builds these files into its program, so it needs nothing beside it, and each release's pages match that release's API.

## The first person

```sh
fella-server invite "Ada"
```

It prints a link, `ORIGIN/join#INVITE`, which can be opened once within 24 hours. The page makes a passkey on the device and shows ten recovery codes, once. After that, Ada signs in at `ORIGIN/sign-in` with the passkey, or with one of the codes.

Once signed in, a person can invite others from the People page.

## Pages

| Path | What you can do there |
|---|---|
| `/join` | Join with an invite. |
| `/sign-in` | Sign in with a passkey or a recovery code. |
| `/` | In a new project, follow the first steps: make an agent, give it a task, see what it did and set a spending limit. Each is ticked once it is done, and the list can be hidden. Below, see the overview: the runs going, the approvals waiting and the open escalations. You see how it is going over 7 or 30 days, with charts of spend, runs, decisions and run time from `/v1/insights` and sentences for what stands out. You also see recent runs, budgets and the server's parts. |
| `/runs` | See the runs, newest first, by state. |
| `/runs/ID` | See one run: its facts, what it does as it happens (its text, tool calls and approvals, from `/v1/runs/{id}/ag-ui`), its answer, and the runs it started, with each subagent marked and a helper's agent named. You also see what it showed on canvases with the answers people gave (read only), its state and cost, and a button to stop it. |
| `/approvals` | See what waits for a person's decision. You approve or decline each one with the session or the passkey its tool asks for, and you see what was decided lately. |
| `/agents` | See the project's agents and whether each is running or idle. |
| `/agents/new` | Make an agent: give it a name, and its settings page opens next. Needs `org:write`, as an agent is a member of the organisation. |
| `/agents/ID` | See one agent's settings, instructions, helpers and the agents it helps, runs and revisions. From here you can pause or resume it, give it a task to start a run, or restore an earlier revision. |
| `/agents/ID/settings` | Edit an agent's settings: instructions, what it runs on (a tier, or a model provider and one of its models; a new agent starts with the ones chosen at setup), harness and effort, who runs its subagents and how many at once, its line for other agents and the agents it may hand work to, tools, skills (each with its version and source, an untrusted plugin's marked, and any it names that the library does not hold kept), a switch for answers on a canvas, hosts and limits. Saving makes its next revision and names every problem at once. |
| `/files` | See the project's files: a folder's folders and files. Make a folder or add a file there, change or take away its shares, see the shares it takes from above, and see whether it is restricted. The first time, you choose where the files are kept: a bucket, with its address, name, folder, region and key given there, or a folder connection. At the top folder, you see where they are kept and can choose another place. |
| `/files/view?path=PATH` | Open one file. Edit and save a text file's words, see its earlier copies or put one back, and move the file. |
| `/memory` | See the project's notes every run is given and how many tokens of memory each run is given. Search the records shared with the project or a group, or forget them. Each agent's memory is linked from here. |
| `/memory/agents/ID` | See one agent's records and search them by words and kind. Open each one to see its versions and other agents' records like it, mark it trusted or untrusted, share it with its group or the project, or forget it. You also see its core notes and can write a record into it. |
| `/tools` | See the MCP servers as cards, each with its logo, whether it is signed in or has its keys, and how many of its tools are on, and below them the tool catalog: each tool, its kind, how its calls are approved and whether it sends or reaches outside. |
| `/tools/servers/new` | Add an MCP server, beside a short guide to the three ways one runs: at an address, then signed in to on its own page; at an address with a key in a header; or as a program on this machine with the folders it may read and change. At `?plugin=P&server=S` the form is filled from a plugin's waiting server, and asks for its secrets. Once it is added, its page opens. |
| `/tools/servers/NAME` | Manage one MCP server: switch its tools on and off, those on listed first, with a box to find one (a tool that writes or deletes is switched on needing approval); sign in to it again, list its tools again, give a header's key again, or remove it. |
| `/tools/new` | Add a webhook tool: give its name, what it does, its address and its arguments' schema, and choose whether a person approves each call. |
| `/tools/NAME` | Change one tool. For a webhook tool you can change its description, address and schema. For any tool you can change its approval, how long an approval waits and what it does outside, and set who decides its calls. Lowering that to any signed-in person asks for your passkey. You can also remove it from the catalog. |
| `/skills` | See the skill library: each skill's name, description, version, files, where it came from (a plugin, marked when untrusted, or the note its saver gave), when it changed and the agents whose settings name it. Filter by name and by plugin. You also see the skills still in the project's files under `Skills/` that the library does not hold, with the agents that name each. |
| `/skills/NAME` | Read one skill: its `SKILL.md`, with the front matter apart and the rest drawn as Markdown, or any other of its files as text. You see its details and the agents that name it, and its versions newest first, each with its time and source. Open an earlier one in place; a version where the skill was removed is marked so. If you are an admin, you can remove the skill while no agent names it, or change it. |
| `/skills?add` | Add a skill, if you are an admin: give its name, write its `SKILL.md` in a text box, and choose any other files one by one or as a folder. They are checked against the library's limits before they are sent. A name the library already holds is turned away with a link to it. |
| `/skills/NAME/change` | Change a saved skill from its current version. The form is filled in with every file, apart from any the server can't give as text. A save over a version someone made in the meantime is turned away with a link to the newer one, and the form keeps what you wrote. |
| `/plugins` | See the Skills page's second tab: each installed plugin with its pack, version, source, whether it is trusted, its skills, its MCP servers waiting for a person and when it changed. |
| `/plugins?install` | Install a plugin, if you are an admin: from a Git repository at a tag, branch or commit (its pack's folder, or folders of skills), or from an archive over HTTPS with its fingerprint. You plan the install first, then apply it on the plan page. |
| `/plugins/NAME` | See one plugin: its skills, its MCP servers (add each one, or, if you are an admin, follow a link to add it on the Tools page, filled from the plugin), a scan of its files, and its details.<br>If you are an admin, you can check for an update, update to another release, trust the plugin, and plan its removal, each through the plan page. The plan page shows each skill and MCP server as new, changed or removed, the scan's findings with their files and lines, whether the plugin will be trusted and when the plan expires. Apply sends its fingerprint. A plan the source changed under is replaced by the new one, and an expired or used plan is planned again. |
| `/connections` | See the connections as cards, each with its service's logo, its kind, how many of its actions are on and whether it is ready, needs a key, a setting or a sign-in, or its sign-in stopped working: those ready, those not set up yet, and those the server itself uses. You also see the project's own services, each with the version in use and any waiting. |
| `/connections/new` | Set a built-in service up again under a name of its own, such as a second account, picked from its logo. |
| `/connections/services/new` | Add a service (RFC 0070): give the service's domain, and its description is looked up in the APIs.guru directory, or choose an OpenAPI description as a JSON file. The server drafts it and shows you its actions with their levels and marks, the hosts its key goes to, what to check and its files. Then save it, to wait for an admin. |
| `/connections/services/NAME` | See one of the project's own services at a version (`?version=N`): its actions, hosts, notes and files, who saved and approved it and its digest, and its versions. If you are an admin, you can approve a version newer than the one in use, after a recent sign-in, or remove the service. You can change its files and save them as the next version. |
| `/connections/NAME` | Manage one connection: give its keys (they are not shown again), check them against the service or remove them, or sign in on the service's own page and do what it needs afterward. Switch its actions on into the catalog or off, and change its settings and its limits on calls, a run's and a day's. Choose the actions the project's applications may call. A connection made by setting a connector up again under a name of its own can also be removed here. |
| `/budgets` | See and set budgets: what the project, a member, a group or runs with a label may spend in a UTC day, week or month, each shown as spent against its limit since its period began. You can set or remove each one, and also change or remove limits on runs at once under the project, an agent or a provider profile, and see how many run now. |
| `/audit` | Read the audit log, newest first. Search it by words, area, who and when, a page at a time, and verify the chain from its first event. |
| `/people` | See the project's people. Invite someone (the link is shown once) or remove them, and end any of the person's own sessions. |


## The look

The console has a sidebar of the pages, and each page is a title over panels. Titles and large figures are set in a serif. It is near black, whatever the device's setting, until the person picks light at the foot of the sidebar, and the browser remembers the choice. On a narrow screen the sidebar becomes a bar of icons across the top, and tables scroll sideways.

The console uses few colors, each with one job, all muted so nothing on a page shouts:

- **Black, white and grey** for the pages, the main button and the page you are on.
- **Blue** `#22698F`, `#79B8DE` in dark mode, for links and what is chosen. The count beside Notifications is a soft blue, as it tells and asks nothing.
- **Gold** `#E0B04A`, only for what waits for a person: the count beside Approvals and Escalations, the dot by the Overview's waiting figures.
- **Teal** `#3A9CAB`, then indigo, for the data in charts, such as the spend of each agent, and for a budget's meter until it is past 80%.
- **The usual colors for a state,** muted: blue for running and queued, green for done and approved, red for failed and declined, amber for a warning, such as a budget past 80%.

An agent is shown by its name, which links to the agent's page. A person's name has their initial beside it, in a plain grey circle.

## Settings

- `FELLA_CONSOLE=off` turns the pages off.
- `FELLA_PASSKEY_ORIGINS` and `FELLA_PASSKEY_DOMAIN` let people use the same passkeys here and on an application's pages at another address.

## Files

Plain JavaScript modules, with no framework and no build step:

- `index.html`, `style.css`
- `logo.svg`: the mark on the pages; `mark.svg`: the same on a black tile, for the browser's tab
- `app.js`: reads the address and draws its page
- `dom.js`: building elements, the parts every page shares (a page's head, a panel, a state, a person's name with their initial, an agent's name linked to its page, the icons), and the words for money, times and errors
- `pages.js`: joining, signing in and the overview
- `insights.js`: the overview's charts and sentences
- `runs.js`: the runs, and one run followed live
- `canvases.js`: a run's canvases, drawn read only with the renderer in `canvas/` (control-plane RFC 0074)
- `canvas/`: agent-canvas's renderer, copied by `scripts/vendor-agent-canvas.sh` and never edited here
- `approvals.js`: deciding approvals
- `agents.js`: the agents, paused, resumed and given tasks, revisions restored
- `agent-settings.js`: an agent's settings, edited
- `tools.js`: the tool catalog and MCP servers
- `logos.js`: the services' logos, from Simple Icons (CC0), drawn as SVG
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

The types in the comments can be checked with:

```sh
npx -p typescript@7.0.2 tsc -p console
```

The server serves each file with a policy that allows its own scripts, styles and `/v1`, and nothing else. That means no inline script, nothing loaded from another site, and no display inside another site's frame.
