# RFC 0064: Managing skills and plugins from the command line and the console

**Status:** Accepted, 2026-12-14, with its question decided (below); built 2026-12-15. Builds on [RFC 0052](0052-a-projects-skill-library.md) (a project's skill library), [RFC 0053](0053-a-projects-plugins.md) (a project's plugins), [RFC 0054](0054-skills-from-a-repository.md) (skills from a repository), [RFC 0055](0055-trusting-a-repositorys-plugin.md) (trusting a repository's plugin), [RFC 0056](0056-scanning-a-plugin.md) (scanning a plugin), [RFC 0058](0058-a-plugins-libraries-looked-up.md) (a plugin's libraries looked up) [RFC 0061](0061-running-a-system-from-the-console.md) (running a system from the console) and fella's [ADR 0005](../../../fella/docs/decisions/0005-fella-is-the-command-line.md) (fella is AgentFellows' command line).

## In one paragraph

The server keeps a project's skills in a library, with every save a version, and installs plugins from Tuff packs by a plan a person reads and an apply that names it. Only an application can use any of it today: the console lists library skills as choices in an agent's settings and nothing more. This RFC gives skills and plugins two more ways in beside the SDK, each on the same `/v1` routes. The `fella` command gains `fella skills` and `fella plugins`, which work after `fella init` with the key `app.env` names. The console gains a Skills page: anyone signed in reads each skill, its versions, its files, where it came from and which agents use it. An admin adds, changes and removes skills, moves skills from the project's files into the library, and installs, updates, trusts and removes plugins, each from a plan that shows what changes and what the scan found. Two small additions to `/v1` support it, and the guide gains a page on skills and plugins.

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
5. **The command line runs a system and nothing more.** A person who started a system with `fella up` writes code or opens a browser to add a skill to it.
6. **The guide stops at saving a skill.** It shows `PUT /v1/skills/{name}` in the agents page and says nothing of plugins, plans, trust or scans. The README's features do not name skills.

## How others do it

- **VS Code** lists installed extensions with their version and publisher, shows what an extension may do before it is installed, and offers updates on the same page.
- **Claude Code** installs plugins from marketplaces, which are Git repositories with a list of plugins, and lists what is installed with a command to update or remove each.
- **Package managers** (npm, Cargo, Homebrew) pin what is installed in a lock file and show what an update changes before it is applied. `npm audit` and OSV report known vulnerabilities in the versions installed.
- **GitHub Actions** recommends pinning a third-party action to a full commit SHA, the same rule RFC 0055 applies to trusting a repository's plugin.
- **Helm's diff plugin** shows what an upgrade would change before it is applied.

An installed list with versions, a plan read before it is applied, and an update that says what it changes are common to them.

## The design

### 1. Three ways in

Skills and plugins are managed on the same `/v1` routes in three ways. The server does the work in each: it fetches a plugin's source, has Tuff's library plan and apply it, checks the fingerprint and scans the files.

| Way in | Who | What decides it may |
|---|---|---|
| An application, with an SDK or HTTP | The application's code | Its key's scopes: `agents:write` for skills, `plugins:write` for plugins |
| The `fella` command | A person at a terminal, a script, CI or a coding agent | The key `app.env` names, or `FELLA_KEY` |
| The console | A person signed in | Their role: an admin changes, everyone reads |

An application decides who says yes before it applies a plan. The command line asks the person at the terminal. The console shows the plan page.

### 2. The `fella` command

Under fella's ADR 0005, through `agentfellows-client`, with the server's address and key from the system's `app.env`, or `FELLA_URL` and `FELLA_KEY`:

```
fella skills list
fella skills show <name> [--version N]
fella skills add <folder> [--name NAME]      # a new version when it exists
fella skills remove <name>
fella skills move <name>                      # from the project's files to the library

fella plugins add <source> [--path DIR | --paths a,b] [--trusted]
fella plugins list
fella plugins show <name>
fella plugins update <name>
fella plugins scan <name>
fella plugins trust <name>
fella plugins remove <name>
```

- **A source** is `github.com/<owner>/<repo>@<tag or branch>`, any Git URL with `@<ref>`, or `--archive <url> --archive-fingerprint sha256:...`. `--path` names the pack's folder when it is not at the repository's top. The archive's fingerprint has an option of its own, since `--fingerprint` names a plan's.
- **A change is shown first.** `add`, `update`, `trust` and `remove` print the plan: each skill new, changed or removed, each MCP server that will wait for a person, the scan's checks, notes and vulnerable libraries, whether the plugin will be trusted, and when the plan expires. Then they ask `Apply? [y/N]`. `--yes` applies without asking only with `--fingerprint <f>`, the fingerprint of a plan already shown, so a script applies only what someone read.
- **A plan that changed** (409 `changed`) is printed again and asked again.
- **Refusals name the fix,** such as the agents that still name a skill being removed.
- **`--json`** on every command prints the server's answer, for scripts and coding agents.
- **`fella skills add`** reads a folder with a `SKILL.md`, sends text files as text and others as base64, checks RFC 0052's limits before sending, and saves with `expect_version`, so a save over someone else's newer version is refused.
- **Waiting MCP servers** are listed with the console's address for adding each as a connection, since a connection's secrets and sign-in are entered there.

### 3. The Skills page

A page in the Maintain group of the menu, after Tools, at `/skills`, with two lists.

- **The library:** each skill's name, description, version, number of files, source, when it last changed and the agents whose current settings name it. A plugin's skill shows its plugin and whether the plugin is trusted. The list filters by name and by plugin.
- **In the project's files:** skills under `Skills/` that the library does not hold, read through `/v1/files`. Each is given to the agents that name it until the library holds a skill of that name.

### 4. A skill's page

At `/skills/{name}`:

- `SKILL.md` drawn with `markdown.js`, from text nodes as every console page draws text, and the list of its other files, each opened as text through `GET /v1/skills/{name}/file`.
- Its versions, newest first, with the source and time of each. Choosing one shows that version's files.
- The agents that name it, each linked to its settings.
- For an admin: **Change**, **Remove**, and for a plugin's skill a link to its plugin in their place, since the library refuses a save over a plugin's skill (`plugin_owned`).

### 5. Changing skills

For an admin, on the Skills page and a skill's page:

- **Add a skill:** a name, `SKILL.md` written in a text box, and any other files, chosen one by one or as a folder from the person's computer. Text files are sent as `text`, others as `base64`, within RFC 0052's limits, which the form checks before sending.
- **Change:** the same form, filled with the current version. It saves with `expect_version`, so a save over a version someone else made since is refused, and the page shows the newer version.
- **Remove:** refused while an agent names the skill. The page names those agents, from the server's 409.
- **Move to the library:** for a skill in the project's files, reads its files and saves them as a library skill with `source` `files:Skills/<name>`. The files stay where they are. From the next run, agents that name it are given the library's version.

### 6. Plugins

The Skills page's second tab, at `/plugins`, lists installed plugins: name, pack, version, source, commit, trusted or not, its skills, its MCP servers waiting for a person, and when it was installed and updated. A plugin's page at `/plugins/{name}` offers an admin the following. Both are outside `/skills/`, since a skill may be named `plugins`.

- **Check for an update:** plans an update from the recorded source. `unchanged` says the release installed is the latest. Otherwise the plan page opens.
- **Update to another release,** for a repository's plugin: a tag, branch or commit, or empty for the newest release tag. A plugin installed at a tag stays at it when checked, so a newer tag is named here.
- **Scan again:** `GET /v1/plugins/{name}/scan`, drawn as the plan page draws a scan.
- **Trust:** plans the change of trust (RFC 0055): an archive source with its fingerprint, or a repository at the full commit installed.
- **Remove:** plans the removal. A removal refused while agents name the plugin's skills names those agents.
- **Add its waiting servers:** each waiting MCP server links to the Connections page's form for an MCP server, filled from the plugin (`from_plugin`), where the admin adds its secrets and sign-in and keeps its tools.

### 7. Installing a plugin

**Install a plugin**, for an admin, asks for the source:

- **A Git repository** and a tag or branch, optionally with the folders of the skills to take (`paths`), for a repository of loose skills (RFC 0054).
- **An archive** over HTTPS with its fingerprint, for a release someone checked.

The console asks the server for a plan and opens the plan page:

- **What changes:** each skill new, changed or removed with its number of files, and each MCP server that will wait for a person.
- **The scan:** checks first, then notes, then libraries with known vulnerabilities, each with the file and line it found.
- **Trust:** whether the plugin will be trusted. An untrusted plugin's skills are outside content, so a run given one sends only through a person's approval (RFC 0050). Trusting is offered only where RFC 0055 allows it.
- **When the plan expires.**

**Apply** sends the plan's fingerprint. When the source changed since the plan was made, the server answers 409 `changed` with a new plan, and the page shows the new plan in its place. A plan applied, expired or replaced is 410, and the page offers to plan again.

### 8. An agent's settings

The skill picker shows each skill's version and source, and marks a skill from an untrusted plugin. Its help points to the Skills page.

### 9. Two additions to `/v1`

- **`agents` on a library skill:** `GET /v1/skills` and `GET /v1/skills/{name}` answer, for each skill, the agents whose current settings name it, as `{id, name}`. The server finds them already when it refuses a removal.
- **A recent sign-in to apply a plan:** applying a plan with a person's session needs a sign-in from the last 10 minutes, as inviting a person does (RFC 0061). Applying changes what every agent given those skills reads. A key, an application's or the one the command line uses, applies as before.

### 10. Roles

Unchanged from RFC 0061, for people. A key is limited by its scopes; the key `fella init` writes has every scope, so the command line may do all of this for the person who holds the system's folder. A viewer and an operator read the Skills page and every plugin, through `agents:read` and `plugins:read`. Changing skills needs `agents:write` and installing plugins `plugins:write`, which only an admin's role holds. The console hides the forms from other roles, as a setup page does.

### 11. The guide and the README

- **A guide page, Skills and plugins,** under Equip after Tools & MCP: what a skill is, the library and its versions, naming skills in an agent's settings and for one run, installing a plugin from a Tuff pack by plan and apply, trust, the scan, waiting MCP servers, updating and removing, each from the command line, the console and the API.
- **The commands page** lists `fella skills` and `fella plugins`.
- **The agents page's Skills section** keeps its example and links to the new page.
- **The README's features:** the Equip row names skills and plugins from Tuff packs.

## Not in this RFC

- **A catalogue of plugins to browse.** The console installs from a source a person names. A reviewed list of packs, as RFC 0059 proposes for MCP servers, is a later RFC.
- **Skills an agent writes for itself.**
- **Choosing a run's skills from the console or the command line.** Runs started from either use the agent's skills.
- **Other command groups,** such as `fella agents` and `fella runs`, each added under fella's ADR 0005 when a need asks for it.

## What does not change

- Plans, applying, trust, scans and the library's versions behave as RFCs 0052 to 0058 say, for applications and the console alike.
- An application's key needs the same scopes, and applies a plan without a recent sign-in.
- fella's supervisor: `up`, `down`, `restart`, `status`, `logs` and `check` still read `fella.toml` alone (fella's ADR 0002).
- A run is given the library's version of a skill when the library holds one, and the project's files otherwise.

## Steps

1. **`/v1`** (built 2026-12-14): `agents` on library skills, and a recent sign-in to apply a plan with a person's session. Exit: a skill an agent names lists that agent; a person whose sign-in is older than 10 minutes is refused applying a plan with `sign_in_again`, and a key is not.
2. **`fella skills` and `fella plugins`** (built 2026-12-15). Exit: on a system made with `fella init`, `fella plugins add` installs a pack from a Git tag after showing its plan and scan and asking; `--yes` without `--fingerprint` is refused; `fella skills add` saves a folder as a new version, and a second save from the older version is refused; every command answers `--json`.
3. **Reading skills in the console** (built 2026-12-15): the Skills page's library, skills in the project's files, and a skill's page with its versions and files. Exit: a viewer opens a skill, reads its `SKILL.md` and an earlier version, and sees which agents use it.
4. **Changing skills in the console** (built 2026-12-15): add, change, remove and move to the library. Exit: an admin adds a skill with a folder from their computer; a second admin's change from the older version is refused and shown the newer one; removing a skill an agent names is refused and names the agent.
5. **Plugins in the console** (built 2026-12-15): the list, a plugin's page, installing from a repository or an archive by the plan page, checking for updates, scanning again, trusting, removing, and adding waiting servers. Exit: an admin installs a pack from a Git tag, reads its scan, applies it, and an agent given one of its skills is given it on its next run; an update shows each skill it changes; removing the plugin is refused while an agent names its skill.
6. **The settings picker** (built 2026-12-15) shows versions, sources and untrusted plugins.
7. **The guide page** (built 2026-12-15), the commands page, the agents page's link and the README's features.

Step 2 is tried against a system made with `fella init`; each console step's pages are tried in a browser against a server started as the compose test starts one.

## Exit criteria

- A person who writes no code installs a plugin from a Tuff pack, from the command line or the console, reads what it adds and what its scan found, and applies it.
- A script installs only a plan someone read, named by its fingerprint.
- Anyone signed in answers which agents use a skill, at which version and from where, from one page.
- No plugin is installed or changed from the console without a person reading the plan that is applied.

## Decided

1. **A recent sign-in to apply a plan from the console,** as for inviting a person, in place of a passkey confirmation each time: lighter for an admin installing several plugins in a row.
