# RFC 0053: A project's plugins

**Status:** Accepted, 2026-11-28; steps 1 to 5 built. Builds on [RFC 0052](0052-a-projects-skill-library.md) (a project's skill library), [RFC 0013](0013-connectors-as-data.md) step 4 (MCP servers) and [RFC 0018](0018-mcp-servers-that-are-programs.md) (MCP servers that are programs).

## Summary

A plugin is a package of an agent's know-how and reach: skills, and the MCP servers its tools come from, published as a Tuff pack in a repository. Today an application that wants plugins installs them itself, with Tuff as a library, and saves each skill into the skill library. This RFC moves that work into the server. An application asks for a **plan**: what installing, updating or removing a plugin would add, change and take away, read from its source and never applied. A person reads it in the application, and the application **applies** that exact plan, named by its fingerprint. The plugin's skills become library skills, its MCP servers wait for a person to add them as connections, and the server keeps the lock file that says which release is installed.

## Why

Installing a plugin well takes more than copying files. The source has to be fetched at an exact version, checked, read for what it holds, compared with what is installed, shown to a person and applied only as shown; an update has to say what it changes; removing one must not leave an agent naming a skill that is gone. Every application that offers plugins would build the same thing, with the same mistakes to make. Tuff already plans and applies packs; the server is where the project's skills and connections already live, so it is the one place where a plugin can be installed whole.

A support desk is the example. Its owner picks "Ticket replies", a plugin of two skills and an MCP server for the desk's ticket system, from the desk's own list of plugins it has checked. The desk asks the server for a plan, shows the owner "Adds two skills, Replying well and Closing a ticket, and asks you to connect the ticket system", and applies it when the owner says yes. The skills reach every agent given them from its next run; the ticket system is added by the owner as any MCP server is, its tools off until kept.

## Design

1. **A plugin's source.** A plan names where the plugin comes from, one of:
   - `{archive: {url, fingerprint, paths?}}`: a `.tar.gz` over HTTPS, such as a GitHub repository's archive at one commit, at most 25 MB, unpacked with only plain files and folders, no path outside the archive's one folder, at most 20,000 files and 100 MB. `fingerprint` is required: the SHA-256 over the files the plan reads, as the application recorded when it checked the plugin; a download that differs is refused. `paths`, when given, picks skills from a repository that holds many (`skills/internal-comms`), and the server writes those as a pack of their own.
   - `{git: {url, ref}}`: a repository and a tag or branch, fetched by Tuff with `git`, for a plugin someone shared that the application has not checked. The server answers 409 `git_missing` when its machine has no `git`.
2. **Planning.** `POST /v1/plugins/plans`, scope `plugins:write`, with `{source, op: "install" | "update" | "remove", name?, trusted?}`. It fetches the source into a folder of its own, asks Tuff for the plan, and keeps it for an hour. It answers `{id, fingerprint, op, name, version, from_version, skills: [{name, change: "new" | "changed" | "removed", files}], mcp_servers: [{name, command | url, change}], notes, expires_at}`. Nothing is installed. `name` is the pack's own unless given; a name another plugin has is refused for an install. An update needs no `source` when the plugin came from an archive or a tag: the server plans from the source it recorded, and answers `unchanged: true` when the installed commit is already the newest, with no plan made.
3. **Applying.** `POST /v1/plugins/plans/{id}/apply`, scope `plugins:write`, with `{fingerprint}`. The server plans again from the same source; when the new plan's fingerprint is the one given, Tuff applies it, and otherwise the answer is 409 `changed` with the new plan, so a person is never held to a plan they did not read. A plan applied, expired or replaced is 410. The application decides who must say yes before it applies; one that wants a passkey asks for RFC 0011's confirm ceremony with the plan's words.
4. **Skills.** Each skill the plan adds or changes is saved to the skill library (RFC 0052), with `source` `plugin:<name>@<version>`, as one change: either every skill of the plan is saved or none is. A skill the plan removes is removed from the library. A plugin's skill takes no name a library skill not of that plugin has, and an install that would is refused when planned. A person cannot save over a plugin's skill through `PUT /v1/skills/{name}`: the answer is 409 `plugin_owned`, since the next update would overwrite it without anyone being told.
5. **MCP servers wait for a person.** An MCP server in the plugin is never started or reached by applying the plan. It is listed on the plugin as waiting, and a person adds it through `/v1/mcp-servers` as today, prefilled from the plugin (`from_plugin: {plugin, server}`), with its secrets and sign-in, and each of its tools off until kept. A program the plugin names runs in RFC 0018's sandbox. Until a person adds it, an agent given the plugin's skills has none of its tools.
6. **Trust.** `trusted` is the application's word that it checked this plugin at this fingerprint; it is accepted only with an archive source. A trusted plugin's skills are the project's own, as RFC 0052 says of every library skill. An untrusted plugin's skills are **outside content**: a run given one is marked as having read outside content from its start, so RFC 0050 holds its sends. An application may mark a plugin trusted later, by planning it again as an update with `trusted: true` and its archive.
7. **Removing.** A `remove` plan is refused with 409 while any agent names one of the plugin's skills, as RFC 0052 refuses removing a skill, and names those agents. Applied, it removes the plugin's skills from the library and its waiting servers; connections a person already added stay, since they are the person's, and the plan's notes say so.
8. **What is kept.** The server keeps each project's Tuff workspace in its own data folder, `plugins/<project>/`, never in the project's files, and the record in `agent_runtime.plugins`: name, version, source, commit, fingerprint, trusted, the lock file's text and when it was installed and updated (schema version 51). The workspace can be rebuilt from the record, so a server moved to a new machine keeps its plugins. `GET /v1/plugins`, scope `plugins:read`, lists them, each with its skills and waiting servers; `GET /v1/plugins/{name}` answers one.
9. **Recorded.** `plugin.planned` with the plan's fingerprint and op, `plugin.installed`, `plugin.updated` with both versions and `plugin.removed`, each with the source, the commit, the fingerprint and the skills' names; the skills' own `skill.saved` and `skill.removed` as RFC 0052 records them.

```mermaid
flowchart LR
  App[Application] -- "1. plan: source, op" --> Server[fella-server]
  Server -- fetch, check fingerprint --> Source[(Archive or git)]
  Server -- Tuff plans --> Plan[Plan with fingerprint]
  Plan --> App
  App -- "2. a person says yes" --> Person[Person]
  App -- "3. apply: fingerprint" --> Server
  Server -- Tuff applies --> Lib[(Skill library)]
  Server -- servers wait --> Wait[MCP servers waiting]
  Person -- adds as a connection --> Broker[fella-broker]
```

## Steps

In this order, each with its tests.

1. **Archive plans and apply, skills only.** The download, the fingerprint, `POST /v1/plugins/plans` for an install, apply with its refusal on a changed plan, the skills saved as one change, `plugin_owned`, the record and its events. Exit: a plugin from a local archive server is planned, refused with a wrong fingerprint, applied, and its skills reach a run with `from: "library"` and their `source`.
2. **Updates and removal.** An update planned from the recorded source, `unchanged` at the same commit, removal refused while an agent names a skill. Exit: an update to a second archive changes one skill and adds one; removal after the agent is changed takes both away.
3. **Trust.** An untrusted plugin's skills marking a run as having read outside content. Exit: a run given an untrusted plugin's skill has its webhook send held as RFC 0050 holds one.
4. **Git sources.** Tuff's `git` checkout for `{git: {url, ref}}` and `git_missing`. Exit: a plugin from a local git repository at a tag installs and updates to the next tag.
5. **MCP servers.** Servers listed as waiting, `from_plugin` on `/v1/mcp-servers`, removal leaving added connections. Exit: a plugin's remote server is added by a person from the plugin and its tools are off until kept.
6. **The client and the SDK.** `plan_plugin`, `apply_plugin`, `plugins`, `plugin` in the Rust client, the SDK regenerated.

Step 1 built on 2026-11-28: schema version 50 (`plugins`, `plugin_plans`), the scopes `plugins:read` and `plugins:write`, `POST /v1/plugins/plans` for an install from an archive, `POST /v1/plugins/plans/{id}/apply`, `GET /v1/plugins` and `GET /v1/plugins/{name}`, `plugin_owned` on saving or removing a plugin's skill, and `plugin.planned` and `plugin.installed`; from step 6, the client's `plugins`, `plugin`, `plan_plugin` and `apply_plugin`, and the SDK's types regenerated. Decided in building:

- Schema version 50, not 51: RFC 0051 is not built yet and takes the next one.
- An archive's source takes `version` and `about` beside `paths`, since the server writes those skills as a pack of its own, named `plugin/<name>`, and a pack has a release and a line. A skill's line is its `SKILL.md`'s `description`. With `paths`, `name` is required.
- The fingerprint, with `paths`: for each folder by its last part, a line `<last part>/<path>` and a line of the file's SHA-256, for each file by path; without, the same for every file of the archive with no folder before the path. Hidden files and folders are left out.
- Tuff records an archive's pack as a local artifact; the server keeps the source itself, on the plugin.
- A pack installed already, or a member whose name another pack holds, is refused with 409 in the server's words before Tuff refuses in its own.
- Applying copies the workspace first and puts it back when saving to the database fails, so Tuff's lock and the record never disagree. One plan or apply runs at a time.
- An apply with a fingerprint that is not its plan's is 400; the 409 `changed` is kept for a source that plans another change now.

Step 2 built on 2026-11-28: `update` and `remove` plans, applied as installs are, recorded as `plugin.updated` (with both releases and the skills taken away) and `plugin.removed`. Decided in building:

- An update names the plugin. With no source, or the source installed, it makes no plan and answers 200 with `unchanged: true` and the plugin as it is, since an archive is pinned; a git source (step 4) is looked up again instead. To the release installed, the same.
- An update's `trusted` is its own: an update from an archive the application did not check leaves the plugin untrusted, whatever it was.
- A removal takes only the plugin's name; a source or `trusted` with it is 400.
- A plan that takes away a skill an agent names is refused with 409 when planned, naming each agent and skill, and again when applied.
- After an update, every skill of the pack is saved again; one whose files did not change makes no new version (RFC 0052). The skills the release dropped are removed from the library.
- Applying a plan whose plugin was removed since, or that Tuff finds is the release installed now, is 410.

Step 3 built on 2026-11-28: a run given a skill an untrusted plugin brought is marked as RFC 0050 marks a run given a file, so it sends only through a person's approval, its proposals marked untrusted, and what it writes to memory is untrusted; `run.skills_given` names those skills as `untrusted`. Decided in building:

- Marked as a run given a file, not as one that read outside content during the run: a send that waits for a person is the check, the same one a file given to a run gets, and a skill is given at the start as a file is. A send that would run unasked waits for a person rather than being refused.
- Changing only a plugin's trust is an update plan with the source installed and another `trusted`: no skills change and Tuff does nothing. Its fingerprint names the source, the trust before and the trust after, so it is not applied once the plugin changed (410). Raising trust needs the archive source, with its fingerprint, as installing trusted does.

Step 4 built on 2026-11-28: `{git: {url, ref?, path?}}`, checked out by Tuff's library (`git::checkout`, then `import::source_pack_of`, so a Claude Code plugin in a repository is imported as Tuff imports one), and 409 `git_missing` when the server's machine has no `git`. Decided in building:

- `ref` is optional: without it, the newest release tag, as Tuff chooses. `path` names the pack's folder when it is not at the top. The address is `https://`; a test server may also take a folder on its machine.
- A plugin from a repository records `git:<commit>` as its fingerprint, and each plan answers its `source_fingerprint`, the archive's or the commit.
- An update of a repository's plugin looks the source up again, with or without the source given: its tag or branch may name a newer commit. At the commit installed it makes no plan, asked before Tuff, which plans a change at the same commit.
- Applying checks the repository out again at the same ref, so a branch or tag that moved since the plan comes back as 409 `changed`, with the new plan.
- A repository's plugin is never trusted: the next commit is nobody's check.

Step 5 built on 2026-11-28: schema version 51 (`plugins.servers`); each MCP server of a plugin is read from what Tuff wrote to `.agents/mcp.json` and kept on the plugin as `servers`, waiting; `from_plugin: {plugin, server}` on `POST /v1/mcp-servers` and `POST /v1/mcp-programs`, still a passkey person's alone, recorded as `plugin.server_added`. Decided in building:

- A waiting server keeps what a person needs to add it and nothing secret: a remote server's address and the names of its headers that carry a secret, or a program's command and the names of its environment variables. The values come from the person when they add it, as for any MCP server.
- Added from a plugin, the address or command is the plugin's: one given that differs is refused, so a person cannot be led to add something other than what the plugin named. A server added already is 409.
- An update keeps which servers a person added, by name; a server the release drops leaves the plugin, and an MCP server a person added from it stays.
- A plan says which servers will wait, and a removal's plan which added servers stay.
- A program from a plugin still runs only in RFC 0018's sandbox, with the folders and network a person gives it when adding it.

## Questions

1. **Who says yes.** The application, with its key, or a person's session at the server? Recommended: the application, as with the skill library: it shows the plan in its own words and owns its approvals; the fingerprint makes sure what it applies is what was shown, and the confirm ceremony is there for one that wants a passkey.
2. **Where the workspace lives.** A folder of the server's, or only the database? Recommended: a folder, since Tuff works on one, rebuilt from the database when missing; the record is what counts.
3. **An untrusted plugin's skills as outside content.** Recommended: yes; a skill is instructions to the agent, and one nobody checked is the plainest case of outside content there is.
4. **Archives from other hosts.** Recommended: any HTTPS address, since the fingerprint is what is trusted, not the host.

## What is not in this RFC

A catalog of plugins: which plugins are worth listing, and checking them, is each application's work, and it supplies the source and the fingerprint. Screens: the application draws the gallery and the card. Automatic updates: an application may plan an update on a schedule and show it, but nothing is applied without its apply. Plugins that bring other parts Tuff knows, such as hooks or commands, until a harness the server runs reads them.

After the five steps, on 2026-11-28, from the first application moving its own plugins onto these: a plan says what each skill and MCP server is for and whether it runs code, as Tuff reads the pack (`description`, `runs_code`), so an application can show it in its own words without reading the pack itself; and an install may be asked with `take_over`. Decided in building:

- `take_over` is for an application moving skills it saved to the library by hand into the plugin they came from: a library skill under one of the plugin's skill names becomes the plugin's when its files are the plugin's exactly, by path and SHA-256; files that differ are refused with 409 when applying, and nothing changes. Without it, such a name is refused as before.
- It is for an install only, and kept on the plan, so a plan that comes back `changed` keeps it.
