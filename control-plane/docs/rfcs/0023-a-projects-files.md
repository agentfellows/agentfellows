# RFC 0023: A project's files

**Status:** Accepted, 2026-11-08. Steps 1 and 3 built (step 3 through [RFC 0022](0022-files-given-with-a-task.md)); steps 2 and 4 not yet. Builds on and replaces the areas of [RFC 0020](0020-a-projects-knowledge.md) (the store, its index and its tools stay), with [RFC 0011](0011-deciding-with-or-without-a-passkey.md) (proposals), [RFC 0018](0018-mcp-servers-that-are-programs.md) (a folder on the machine), [RFC 0019](0019-files-a-service-makes.md) (files a service makes) and [RFC 0022](0022-files-given-with-a-task.md) (files given with a task).

## Summary

RFC 0020 made a project's knowledge a folder of Markdown files, each agent given areas of it to read or change. That answered where knowledge lives, not how a team works with files: whose a file is, where an agent's work lands, how one agent hands work to another, how a folder is kept from most of a department, what happens to an agent's files when it leaves.

This RFC makes the store the project's files, kept as an organisation keeps its employees' files. Every agent has a folder of its own, private to it and to the project's people. Shared folders belong to the project, not to an agent, and are shared with agents and groups, each with a role. A folder inside may be restricted to fewer. An agent saves into its own folder unless told otherwise, saves elsewhere only where its role allows, and asks a person when it may not. An agent that leaves hands its folder to someone. The files are ordinary files in one folder on the machine; a person who wants a copy in the cloud lets Google Drive or OneDrive sync that folder, and nothing here changes.

## What it must do

- **Private by default.** An agent's own folder is its own; a group, a department included, gets nothing it was not given.
- **Shared work belongs to the project.** A shared folder outlives every agent that worked in it.
- **One way to give access:** a share on a folder, to an agent or a group, with a role. Nothing else grants a file.
- **Restrict a folder inside a shared one** without restructuring.
- **Never widen access by surprise:** an agent never gains access by asking, by being messaged, or by a file being given to it for one run.
- **Files as files:** any kind, readable in Finder and by a sync client, the server keeping only an index and records it can build again.

## The layout

```
<files>/
├── People/<person>/        each person's own
├── Agents/<agent>/         each agent's own
│   └── Left/<agent> (<date>)/
└── Shared/<folder>/…       the project's, shared folder by folder
```

The server makes `People/`, `Agents/` and `Shared/` when the place is set, and an agent's folder when the agent is made. An agent's folder is recorded by its id (`agent_runtime.file_owners`), so renaming the agent never loses it; the folder keeps its first name until a person renames it.

The place is RFC 0020's: a folder connection that may change exactly one folder, normally a folder on the machine run by `fella-fs`. A Google Drive folder through the broker stays possible, but a folder on the machine synced by the provider's own desktop client is recommended: it needs no sign-in, no calls and no limits, and the server cannot tell the difference.

## Shares and roles

A share gives a member a role on a folder of `Shared/`, or on any folder a person chooses:

| Role | May |
|---|---|
| `read` | list, search and read |
| `add` | read, and save new files; change only files it made |
| `change` | read, save, change, move and delete |
| `manage` | change, and share the folder with agents |

A member is an agent, a group of the organisation (its members now and later), or `everyone` (every agent of the project). A share on a folder covers the folders inside it, unless one is **restricted**: a restricted folder takes no shares from above, only its own. An agent's own folder is restricted, its agent holding `change` and nothing else holding a share until someone shares it.

An agent's role on a path is the highest any of its shares gives, walking up from the path and stopping after the first restricted folder. People of the project reach every folder; what a person may change follows RFC 0011's deciders. Shares are kept in `agent_runtime.file_shares` and `agent_runtime.file_restricted`; a file's maker in `agent_runtime.knowledge_files.made_by`.

Every share made, changed or removed, and every folder restricted or opened, is audited (`files.shared`, `files.unshared`, `files.restricted`, `files.opened`) with the member, the folder and the roles before and after.

## The agent's tools

RFC 0020's four tools keep their names and now reach the files an agent may read:

- `knowledge_search`: passages of text files the agent may read, or of one `folder` of them.
- `knowledge_list`: the files it may read, of any kind, with each one's size, maker and when it changed, and its own folder named.
- `knowledge_read`: a text file it may read. Other kinds are named with their size; a run reads them when they are given with a task (RFC 0022).
- `knowledge_save`: saves Markdown as `name` into `folder`, or into the agent's own folder without one. A folder it may not save in is refused with a sentence and nothing written. An older caller's `path` still works, a bare name going into its own folder.

Step 2 adds `files_request`: asks a person for a role on a folder, saying why. It is a proposal (RFC 0011) whose answer is one of: save this file there once, give the role, or no. Asking never grants anything by itself.

A file a service makes (RFC 0019) is saved into the agent's own folder when the connection's `save_to` is `files`, the project's files being a place like any other.

## Leaving

When an agent is retired its folder moves to `Agents/Left/<agent> (<date>)/`, restricted, shared with `manage` to the member a person chooses, by default its manager in the organisation. Files it made in shared folders stay where they are. Recorded as `files.moved`.

## Carried over

Each RFC 0020 area becomes a share on that folder with `read` or `change`; the area `*` becomes a share on the whole store, which never reaches `People/`, `Agents/` or any agent's own folder, those being restricted. `GET` and `PUT /v1/agents/{id}/knowledge-areas` still answer, reading and setting the agent's shares by name. A store whose files are not yet in the layout keeps them where they are: a folder outside `People/`, `Agents/` and `Shared/` is treated as shared, reached only by shares.

## Steps

1. Shares, roles, groups, restricted folders and own folders; the layout; listings of every kind of file; access checks in the four tools; areas carried over; the API a person shares through. **Built.**
2. Saving where asked, `files_request` as a proposal, files a service makes saved into the agent's folder.
3. Files given with a task (RFC 0022), uploaded into the agent's own folder.
4. Leaving, and agents with `manage` sharing onward.
