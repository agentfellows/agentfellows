# RFC 0064: Skills and plugins in the console

**Status:** Proposed, 2026-12-13. Builds on [RFC 0052](0052-a-projects-skill-library.md) (a project's skill library), [RFC 0053](0053-a-projects-plugins.md) (a project's plugins), [RFC 0054](0054-skills-from-a-repository.md) (skills from a repository), [RFC 0055](0055-trusting-a-repositorys-plugin.md) (trusting a repository's plugin), [RFC 0056](0056-scanning-a-plugin.md) (scanning a plugin), [RFC 0058](0058-a-plugins-libraries-looked-up.md) (a plugin's libraries looked up) and [RFC 0061](0061-running-a-system-from-the-console.md) (running a system from the console).

## In one paragraph

The server keeps a project's skills in a library, with every save a version, and installs plugins from Tuff packs by a plan a person reads and an apply that names it. Only an application can use any of it today: the console lists library skills as choices in an agent's settings and nothing more. This RFC adds a Skills page to the console. Anyone signed in reads each skill, its versions, its files, where it came from and which agents use it. An admin adds, changes and removes skills, moves skills from the project's files into the library, and installs, updates, trusts and removes plugins, each from a plan that shows what changes and what the scan found. Two small additions to `/v1` support it, and the guide gains a page on skills and plugins.

## Words used here

- **Skill:** a folder holding a `SKILL.md` and any files beside it, given to a run read-only (RFC 0040).
- **Skill library:** the skills the server keeps for a project, each save a version that never changes (RFC 0052).
- **A skill in the project's files:** a skill under `Skills/<name>/` in the project's files, the home skills had before the library. A run is given the library's version of a skill when the library holds one.
- **Plugin:** skills, and MCP servers for their tools, published as a Tuff pack in a repository and installed by the server (RFC 0053).
- **Plan:** what installing, updating or removing a plugin would change, read from its source, kept an hour, with a fingerprint.
- **Trusted:** a person's word that they checked a plugin at its fingerprint. An untrusted plugin's skills are outside content.
- **Scan:** pattern checks of a plugin's files and known vulnerabilities in its libraries, carried by every plan (RFC 0056, RFC 0058). Advice only.

## Why

1. **Skills have no page.** The console shows library skills only as choices in an agent's settings, by name and description. Nobody can read a skill's text, its versions, where it came from or which agents use it without code. The settings page's help says a skill is a folder under `Skills/` in the project's files, which was true before the library.
2. **Installing a plugin needs code.** Planning, applying, scanning, updating and removing are on `/v1` (RFCs 0053 to 0058), and only an application calls them. An admin who finds a Tuff pack writes a script to see what it would add.
3. **The scan has nowhere to be read.** A plan carries checks worth reading before trusting a plugin, and known vulnerabilities in its libraries. No page shows them before a person says yes.
4. **A plugin's MCP servers wait unseen.** Applying a plan lists its MCP servers as waiting for a person to add them as connections. The console does not say they are waiting, so an agent given the plugin's skills runs without their tools.
5. **The guide stops at saving a skill.** It shows `PUT /v1/skills/{name}` in the agents page and says nothing of plugins, plans, trust or scans. The README's features do not name skills.

## How others do it

- **VS Code** lists installed extensions with their version and publisher, shows what an extension may do before it is installed, and offers updates on the same page.
- **Claude Code** installs plugins from marketplaces, which are Git repositories with a list of plugins, and lists what is installed with a command to update or remove each.
- **Package managers** (npm, Cargo, Homebrew) pin what is installed in a lock file and show what an update changes before it is applied. `npm audit` and OSV report known vulnerabilities in the versions installed.
- **GitHub Actions** recommends pinning a third-party action to a full commit SHA, the same rule RFC 0055 applies to trusting a repository's plugin.
- **Helm's diff plugin** shows what an upgrade would change before it is applied.

An installed list with versions, a plan read before it is applied, and an update that says what it changes are common to them.

## The design

### 1. The Skills page

A page in the Maintain group of the menu, after Tools, at `/skills`, with two lists.

- **The library:** each skill's name, description, version, number of files, source, when it last changed and the agents whose current settings name it. A plugin's skill shows its plugin and whether the plugin is trusted. The list filters by name and by plugin.
- **In the project's files:** skills under `Skills/` that the library does not hold, read through `/v1/files`. Each is given to the agents that name it until the library holds a skill of that name.

### 2. A skill's page

At `/skills/{name}`:

- `SKILL.md` drawn with `markdown.js`, from text nodes as every console page draws text, and the list of its other files, each opened as text through `GET /v1/skills/{name}/file`.
- Its versions, newest first, with the source and time of each. Choosing one shows that version's files.
- The agents that name it, each linked to its settings.
- For an admin: **Change**, **Remove**, and for a plugin's skill a link to its plugin in their place, since the library refuses a save over a plugin's skill (`plugin_owned`).

### 3. Changing skills

For an admin, on the Skills page and a skill's page:

- **Add a skill:** a name, `SKILL.md` written in a text box, and any other files, chosen one by one or as a folder from the person's computer. Text files are sent as `text`, others as `base64`, within RFC 0052's limits, which the form checks before sending.
- **Change:** the same form, filled with the current version. It saves with `expect_version`, so a save over a version someone else made since is refused, and the page shows the newer version.
- **Remove:** refused while an agent names the skill. The page names those agents, from the server's 409.
- **Move to the library:** for a skill in the project's files, reads its files and saves them as a library skill with `source` `files:Skills/<name>`. The files stay where they are. From the next run, agents that name it are given the library's version.

### 4. Plugins

The Skills page's second tab lists installed plugins: name, pack, version, source, commit, trusted or not, its skills, its MCP servers waiting for a person, and when it was installed and updated. A plugin's page at `/skills/plugins/{name}` offers an admin:

- **Check for an update:** plans an update from the recorded source. `unchanged` says the release installed is the latest. Otherwise the plan page opens.
- **Scan again:** `GET /v1/plugins/{name}/scan`, drawn as the plan page draws a scan.
- **Trust:** plans the change of trust (RFC 0055): an archive source with its fingerprint, or a repository at the full commit installed.
- **Remove:** plans the removal. A removal refused while agents name the plugin's skills names those agents.
- **Add its waiting servers:** each waiting MCP server links to the Connections page's form for an MCP server, filled from the plugin (`from_plugin`), where the admin adds its secrets and sign-in and keeps its tools.

### 5. Installing a plugin

**Install a plugin**, for an admin, asks for the source:

- **A Git repository** and a tag or branch, optionally with the folders of the skills to take (`paths`), for a repository of loose skills (RFC 0054).
- **An archive** over HTTPS with its fingerprint, for a release someone checked.

The console asks the server for a plan and opens the plan page:

- **What changes:** each skill new, changed or removed with its number of files, and each MCP server that will wait for a person.
- **The scan:** checks first, then notes, then libraries with known vulnerabilities, each with the file and line it found.
- **Trust:** whether the plugin will be trusted. An untrusted plugin's skills are outside content, so a run given one sends only through a person's approval (RFC 0050). Trusting is offered only where RFC 0055 allows it.
- **When the plan expires.**

**Apply** sends the plan's fingerprint. When the source changed since the plan was made, the server answers 409 `changed` with a new plan, and the page shows the new plan in its place. A plan applied, expired or replaced is 410, and the page offers to plan again.

### 6. An agent's settings

The skill picker shows each skill's version and source, and marks a skill from an untrusted plugin. Its help points to the Skills page.

### 7. Two additions to `/v1`

- **`agents` on a library skill:** `GET /v1/skills` and `GET /v1/skills/{name}` answer, for each skill, the agents whose current settings name it, as `{id, name}`. The server finds them already when it refuses a removal.
- **A recent sign-in to apply a plan:** applying a plan with a person's session needs a sign-in from the last 10 minutes, as inviting a person does (RFC 0061). Applying changes what every agent given those skills reads. An application's key applies as before.

### 8. Roles

Unchanged from RFC 0061. A viewer and an operator read the Skills page and every plugin, through `agents:read` and `plugins:read`. Changing skills needs `agents:write` and installing plugins `plugins:write`, which only an admin's role holds. The console hides the forms from other roles, as a setup page does.

### 9. The guide and the README

- **A guide page, Skills and plugins,** under Equip after Tools & MCP: what a skill is, the library and its versions, naming skills in an agent's settings and for one run, installing a plugin from a Tuff pack by plan and apply, trust, the scan, waiting MCP servers, updating and removing, each from the console and from the API.
- **The agents page's Skills section** keeps its example and links to the new page.
- **The README's features:** the Equip row names skills and plugins from Tuff packs.

## Not in this RFC

- **A catalogue of plugins to browse.** The console installs from a source a person names. A reviewed list of packs, as RFC 0059 proposes for MCP servers, is a later RFC.
- **Skills an agent writes for itself.**
- **Choosing a run's skills from the console.** Runs started from the console use the agent's skills.

## What does not change

- Plans, applying, trust, scans and the library's versions behave as RFCs 0052 to 0058 say, for applications and the console alike.
- An application's key needs the same scopes, and applies a plan without a recent sign-in.
- A run is given the library's version of a skill when the library holds one, and the project's files otherwise.

## Steps

1. **`/v1`:** `agents` on library skills, and a recent sign-in to apply a plan with a person's session. Exit: a skill an agent names lists that agent; a person whose sign-in is older than 10 minutes is refused applying a plan with `sign_in_again`, and an application's key is not.
2. **Reading skills:** the Skills page's library, skills in the project's files, and a skill's page with its versions and files. Exit: a viewer opens a skill, reads its `SKILL.md` and an earlier version, and sees which agents use it.
3. **Changing skills:** add, change, remove and move to the library. Exit: an admin adds a skill with a folder from their computer; a second admin's change from the older version is refused and shown the newer one; removing a skill an agent names is refused and names the agent.
4. **Plugins:** the list, a plugin's page, installing from a repository or an archive by the plan page, checking for updates, scanning again, trusting, removing, and adding waiting servers. Exit: an admin installs a pack from a Git tag, reads its scan, applies it, and an agent given one of its skills is given it on its next run; an update shows each skill it changes; removing the plugin is refused while an agent names its skill.
5. **The settings picker** shows versions, sources and untrusted plugins.
6. **The guide page,** the agents page's link and the README's features.

Each step's pages are tried in a browser against a server started as the compose test starts one.

## Exit criteria

- An admin who writes no code installs a plugin from a Tuff pack, reads what it adds and what its scan found, and applies it.
- Anyone signed in answers which agents use a skill, at which version and from where, from one page.
- No plugin is installed or changed from the console without a person reading the plan that is applied.

## Open questions

1. **A recent sign-in or a passkey confirmation to apply.** This RFC proposes a recent sign-in, as for inviting a person. RFC 0011's confirm ceremony would ask for a passkey with the plan's words each time. A recent sign-in is lighter for an admin installing several plugins in a row.
