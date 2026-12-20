# Give agents skills

Skills give agents your team's know-how, such as how you write release notes or review a change. A skill is a folder of instructions for one kind of task, with a `SKILL.md` and any files it needs. A run receives its agent's skills as read-only. The agent sees each skill's name and description, and reads the rest when the task calls for it.

A plugin is a [Tuff](tuff.md) pack that the server installs. It carries skills, and MCP servers for a person to add. Each change to a plugin is planned first, then read, and then applied.

## Before you start

You'll need the [SDK](sdk.md)'s client, `fella`. A key needs `agents:write` to save skills and `plugins:write` to plan and apply.

## Write a skill

A skill's `SKILL.md` starts with its name and a description, then says how to do the task:

```markdown
---
name: release-notes
description: How we write release notes.
---

One line for each change, newest first.
```

The agent first sees only the name and description, so a description that says when to use the skill helps it choose well.

## Save it to the library

The project keeps its skills in a library. Each save is a new version that stays unchanged afterwards, and a run is given the current version of each skill its agent names. This saves a new skill:

```ts
const skillText = [
  "---",
  "name: release-notes",
  "description: How we write release notes.",
  "---",
  "",
  "One line for each change, newest first.",
].join("\n");

await orThrow(
  fella.PUT("/v1/skills/{name}", {
    params: { path: { name: "release-notes" } },
    body: { files: [{ path: "SKILL.md", text: skillText }], expect_version: 0 },
  }),
);
```

```python
skill_text = """---
name: release-notes
description: How we write release notes.
---

One line for each change, newest first.
"""

fella.save_skill(
    "release-notes",
    files=[{"path": "SKILL.md", "text": skill_text}],
    expect_version=0,
)
```

The library's rules:

- **Names** use a to z, 0 to 9 and single hyphens, up to 64 characters, such as `release-notes`.
- **Limits** are 100 files, 1 MB a file and 5 MB in all.
- **A save names the version it replaces,** with `expect_version`. If someone saved a newer version in the meantime, the save is turned away with `conflict`, and you can read the new version and save again. `0` adds a new skill, and it is turned away when the library already holds that name.
- **Removing a skill** isn't accepted while an agent's settings name it, so remove it from those agents first. Its versions are kept.
- **A plugin's skill** changes only with its plugin. A save over it is turned away with `plugin_owned`.

### Use a skill from the project's files

A skill in the project's [files](files.md) under `Skills/<name>/` is given to a run as long as the library holds no skill of that name. **Move to the library** saves it as a library skill, with the source `files:Skills/<name>`, and leaves the files where they are.

## Give an agent skills

Name the skills in the agent's settings, under `skills`. A run can be given fewer with its own `skills`, as [Create and run agents](agents.md#start-a-run) shows. Each run records the skills it was given, with their versions and files, in the [audit trail](audit-log.md) as `run.skills_given`.

## Install a plugin

A plugin comes from one of two sources:

- **A Git repository** at a tag, a branch or a commit. When you name none, the newest release tag is used. `path` names the pack's folder when it isn't at the top. `paths` picks folders of skills from a repository that isn't a pack, and the server makes a pack of them. The server's machine needs `git`.
- **An archive,** a `.tar.gz` over HTTPS, with its `sha256:` fingerprint. An archive that doesn't match the fingerprint is turned away.

The server fetches the source and plans the change. The plan lists:

- each skill and MCP server, new, changed or removed;
- what a scan of its files found;
- whether the plugin will be trusted;
- when the plan expires, an hour after it is made.

To apply a plan, send its fingerprint. The server plans again and applies the change only when nothing changed. When the source changed, the answer is `409` with code `changed`, together with the new plan to read. A plan that was already applied, replaced or has expired answers `410`.

A plugin's skills are saved to the library as one change, each with the source `plugin:<name>@<version>`.

This plans a plugin, shows the plan to the person deciding, then applies it:

```ts
const plan = await orThrow(
  fella.POST("/v1/plugins/plans", {
    body: {
      op: "install",
      source: { git: { url: "https://github.com/example/review-pack", ref: "v1.2.0" } },
    },
  }),
);
// An install always plans; only an update can answer `unchanged`.
if ("unchanged" in plan) throw new Error("nothing to install");
// Show plan.skills, plan.mcp_servers and plan.scan to the person deciding.
await orThrow(
  fella.POST("/v1/plugins/plans/{id}/apply", {
    params: { path: { id: plan.id } },
    body: { fingerprint: plan.fingerprint },
  }),
);
```

```python
plan = fella.plan_plugin(
    op="install",
    source={"git": {"url": "https://github.com/example/review-pack", "ref": "v1.2.0"}},
)
# Show plan["skills"], plan["mcp_servers"] and plan["scan"] to the person deciding.
fella.apply_plugin_plan(plan["id"], fingerprint=plan["fingerprint"])
```

## Decide whether to trust a plugin

The skills of an untrusted plugin count as outside content. A run that is given one can send things only through a person's approval, and its approval requests are marked untrusted. A plugin is installed as untrusted unless you say it was checked:

- **An archive** is trusted at its fingerprint.
- **A repository** is trusted only at a commit named in full: the commit it is installed at.

An update installs a new release as untrusted until you trust it again.

## Read the scan

The scan reads the plugin's files and lists what its pattern checks found, each with its file and line:

- **Checks** are worth reading before you trust the plugin, such as words that try to steer the model, a secret, or a script that is downloaded and run in one step.
- **Notes** are good to know, such as the sites the plugin names and the scripts it runs.
- **Libraries** are the ones its dependency lists name at an exact version, which are looked up for known vulnerabilities at [OSV](https://osv.dev). [`FELLA_OSV_URL`](settings.md) sets the server, and `off` looks nothing up.

The scan is advice: it can miss real problems and can flag harmless things, so your own reading still matters.

## Add a plugin's MCP servers

Installing a plugin doesn't start its MCP servers. Each one waits for a person to add it as an [MCP server](tools.md), with its secrets and sign-in. Until then, an agent given the plugin's skills runs without that server's tools.

## Update or remove a plugin

An update plans from the source on record, or from another source you name, such as a newer tag. When the release is the one already installed, the answer is `unchanged` and nothing is planned.

A removal takes the plugin's skills out of the library. It isn't accepted while an agent's settings name one of them, so remove them from those agents first.

## Use the console

**Skills**, under Maintain, lists the library, with each skill's version, its source and the agents that name it, along with the skills in the project's files that the library doesn't hold yet. A skill's page shows its `SKILL.md`, its other files and its versions. The **Plugins** tab lists the plugins, and a plugin's page shows its skills, its MCP servers and a scan of its files.

Admins add, change, remove and move skills, and install, update, trust and remove plugins through the plan page. A waiting MCP server's **Add it** opens the Tools page with the server filled in. If you signed in more than 10 minutes ago, applying a plan asks for your passkey. Viewers and operators can read every page.

An agent's settings list each skill with its version and source, and mark the skills of an untrusted plugin.

## Use the command line

With a system created by `fella init`, `fella skills` and `fella plugins` use the key in its `app.env`. `FELLA_URL` and `FELLA_KEY` point them to another server.

```sh
fella skills add ./release-notes
fella skills list
fella plugins add github.com/example/review-pack@v1.2.0
```

`fella plugins add`, `update`, `trust` and `remove` print the plan and ask before applying it. In a script, `--json` prints the plan, and `--yes --fingerprint <f>` applies that plan only. See [Commands](commands.md#fella) for the details.

## Next steps

- Give agents the tools their skills call with [Tools & MCP](tools.md).
- See which skills each run was given in the [audit trail](audit-log.md).

Reference: [Sandboxed agents API](api/agents.md).
