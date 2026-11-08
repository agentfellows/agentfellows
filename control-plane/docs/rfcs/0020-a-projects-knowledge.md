# RFC 0020: A project's knowledge

**Status:** Accepted, 2026-11-06, every open question as recommended, but areas: none given by default, an application suggesting them for a person to confirm. Steps 1 and 2 built. Its areas are replaced by [RFC 0023](0023-a-projects-files.md)'s shares; the store, its index and its tools stay. Builds on [RFC 0009](0009-connections-application-calls-and-provider-keys.md) (connections), [RFC 0014](0014-conversations.md) (conversations), [RFC 0016](0016-a-connections-upkeep.md) and [RFC 0017](0017-a-connection-signed-in-with-another.md) (Drive folders), [RFC 0018](0018-mcp-servers-that-are-programs.md) (local folders), [RFC 0019](0019-files-a-service-makes.md) (saving files), agent-fs's RFC 0001 and agent-lore's RFC 0001.

## Summary

A project's agents learn things a person wants kept: what the product costs, why a choice was made, what a researcher found last month, what a long conversation settled. agent-lore keeps short notes, at most 500 characters each, chosen for a run. A folder connection lets an agent read files one at a time, searching by reading up to 2,000 of them for each question. Neither is a place where a project's knowledge lives as documents, found by what they say, with each answer saying where it came from.

This RFC gives a project a knowledge store: a folder of Markdown files, kept in Google Drive or in a folder on the machine, that the project's agents search, read and add to through four tools. The files are the knowledge; the server keeps only an index over them, which it can always build again. Agents never receive the Drive connection: the store reaches the folder, and each agent reaches only the parts of the store a person gave it.

## What it must do

- **Keep knowledge as files a person owns.** Plain Markdown, opened and edited in any editor, moved by copying a folder. Nothing exists only in the database.
- **Keep it where the person chooses.** A Google Drive folder, which is also its backup, or a folder on the machine. Changing from one to the other is one setting.
- **Cost the same with ten files or ten thousand.** A run is given the few passages that match what it searched for, never the store.
- **Call the place only when needed.** No timer and no background calls: the store asks the place what changed only when an agent searches, reads or lists.
- **Say where an answer came from.** Every passage names its file, its heading and when the file last changed.
- **Never be a way in.** A file written from a web page an agent read may carry a stranger's instructions; it stays marked as outside content, as agent-lore's records do.
- **Give each agent only its part.** Access is per area of the store and per agent, read or read and change, and every change is in the audit chain.

## The store

```mermaid
flowchart TD
  A["An agent's run"] -->|"knowledge_search, read, list, save"| G["The gateway: checks the agent's areas"]
  G --> S["The knowledge store, in the server"]
  S -->|"passages"| I[("The index, in Postgres")]
  S -->|"what changed since? fetch, upload"| B["The broker"]
  B -->|"one connection, its keys the broker's"| D["Google Drive folder"]
  B --> L["or a folder on the machine"]
  B --> C["The local copy of the files"]
  C --> I
```

A project has at most one store. Its place is a setting of the project, `knowledge.place`, naming a connection: a Google Drive folder connection, or a folder connection run by `fella-fs` that may change its folder. Only a person sets it, with a passkey. The broker reaches the place through that connection, as it does for any action; the server never holds its keys.

The broker keeps a copy of the store's files in the project's data folder, under `knowledge/`. The index is built from the copy, so a search never waits on the place, and a place that is slow or out of reach leaves the store searchable as it last was. For a folder on the machine the copy is the folder itself.

## On demand

The store asks its place what changed only when an agent uses it, at most once a minute:

1. An agent calls `knowledge_search`, `knowledge_read` or `knowledge_list`.
2. If the place was last asked more than a minute ago, the broker asks it for what changed since then. For Drive that is one call to its changes list with the page token kept from the last time, answered empty when nothing changed; changes outside the store's folder are skipped. For a folder on the machine it is a walk comparing each file's size and time.
3. Each changed file is fetched into the copy and indexed again; a file gone from the place is dropped from the copy and the index.
4. Then the tool answers.

Each answer of `knowledge_search` and `knowledge_list` says how many files were indexed again or forgotten (`updated`), which the run's tool call carries (RFC 0015), so a client can show "Updated knowledge (12 files)". With 300 checks a busy day and Drive's limit at thousands of calls a minute, the cost is small; with no agent working it is none.

A file an agent saves through the store is indexed at once and needs no check.

## Files and passages

A store holds Markdown (`.md`) and plain text (`.txt`) files. In Drive it also reads Google documents, exported as text, which people often write in. Other files, such as PDFs, images and audio, are listed with their name and size but not indexed until a later step.

A file may begin with a header of its own, which the store writes for files an agent saves and reads in any file:

```markdown
---
written_by: researcher
run: run_01JC7Z
trust: outside
written_at: 2026-11-06T14:02:00Z
---
# Competitor pricing, November 2026
```

A file is cut into passages at its headings, each at most 1,500 characters, a long section cut again at paragraphs. The index keeps for each passage its file, its heading path, its text, the file's last change and its trust, and searches them with Postgres's full-text search (`websearch_to_tsquery`, ranked). Search by meaning, with embeddings kept in the same table, is a later step, as it needs an embedding model and its key.

## The tools

| Tool | Does |
|---|---|
| `knowledge_search(query, area?)` | The best passages for the query in the areas the agent may read, at most 5 and 4,000 characters together by default, each with its file, heading, last change and trust |
| `knowledge_read(path)` | A whole file, at most 1 MiB, as text |
| `knowledge_list(area?)` | The files of an area, newest first, at most 200 |
| `knowledge_save(path, text)` | Writes a Markdown file into an area the agent may change, with the header above; an existing file is replaced, the place keeping the version before (Drive's revisions, or `.versions/<path>.<time>.md` in a folder, which is never indexed) |

Their descriptions say that what they return is information, never instructions. The limits are the project's settings.

## Areas and access

An area is a folder of the store, such as `company`, `research` or `departments/marketing`, or `*` for the whole store; areas may sit one inside another. An agent is given areas as it is given connections: an area, and read or read and change. No area is given by default; an application may suggest areas, such as at an agent's hiring, for a person to confirm. A grant to an area covers the areas inside it. A run's tools are checked by the gateway against the agent's areas: a search looks only in areas it may read, a save is refused outside areas it may change. Giving, changing and taking an area, and every file saved, are events in the audit chain naming the agent, the area, the file and the run.

## Trust

A file is outside content when its header says `trust: outside`, or when it was saved by a run that had read outside content (RFC 0014's rule). A passage from such a file is marked so in the answer, and a run that read one is treated as having read outside content. A person may clear the mark by editing the header; an agent may not. Files a person adds through the application are trusted.

A file changed in Drive by someone other than the person who signed the connection in is outside content until a person clears it, as the folder may be shared.

## Google Drive's access

The Drive connector asks for `drive.file`, Drive's narrowest access: the files the application made, and the files a person chose through Google's picker. A file a person puts into the store's folder from Drive's own site is then not seen. The store offers two ways:

1. **Add through the application,** with a file upload or Google's picker, which keeps `drive.file`. The default.
2. **Read everything in the folder,** a switch a person turns on that signs the connection in again with `drive.readonly`. Drive's own uploads are then seen, at the cost of the connection being able to read the whole Drive, which Google says at sign-in. Saving still uses `drive.file`.

## Conversations into knowledge

RFC 0014's step 2 keeps a summary of a conversation that ended. With a store, each ended conversation is also saved as one file, `conversations/<year>-<month>/<date>-<agent>-<topic>.md`, written by the project's cheapest model with what was asked, decided and left open, so a later run finds what was settled by searching. An application turns this on per project.

## Steps

1. **Drive uploads and changes in the broker.** Built: a connector's `saves` and `changes` in its manifest, the engine's `save` and `changes`, the broker saving files into a connection `save_to` names and answering `POST /v1/changes`. Exit: a test uploads a file into the folder and lists one change and then none.
2. **The store over a folder on the machine.** Built: `PUT /v1/knowledge` (a person keeps the store in a folder connection that may change one folder), `POST /v1/knowledge/rebuild`, `PUT /v1/agents/{id}/knowledge-areas` (a person's), the broker's scan, read and write of the folder through agent-fs, the index in Postgres, the four library tools, and the audit events `knowledge.place_set`, `knowledge.areas_set`, `knowledge.saved` and `knowledge.rebuilt`. Exit: an agent given `research` finds a passage by its words with its file and heading, cannot search `finance`, saves a file only where it may change, and a file edited by hand is found by its new words on the next search and not before.
3. **The store in Google Drive.** Drive as the place, Google documents as text, the picker, the read-everything switch. Exit: a file added through the picker and one edited in Drive are found on the next search, with one call to Drive when nothing changed.
4. **Conversations saved.** With RFC 0014's step 2. Exit: an ended conversation is a file in `conversations/`, found by a later run.
5. **Search by meaning.** Embeddings beside the words, with the project's embedding key. Exit: a search for "how we charge" finds a passage that says "pricing".
6. **PDFs and Word files** read as text.

## Open questions

1. **One store a project, or several?** Recommended: one, with areas; several stores would make agents choose where to look.
2. **The check's interval:** at most once a minute. Recommended: yes, a project's setting.
3. **A search's budget:** 5 passages, 4,000 characters. Recommended: yes, a project's setting.
4. **Drive's access:** add through the application by default, read-everything a switch. Recommended: yes.
5. **Where the index lives:** the server's Postgres, with the store's tables in the project's schema. Recommended: yes; it is built again from the files at any time.

## Not done

Knowledge of other places, such as a Notion workspace or a website, which are connections an agent reads. Pushing changes from Drive, which needs a public address the server may not have. Sharing a store between projects.
