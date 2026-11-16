# RFC 0029: A person reads and changes a text file

**Status:** Proposed and built, 2026-11-16. Builds on [RFC 0020](0020-a-projects-knowledge.md) (the project's files and their index) and [RFC 0023](0023-a-projects-files.md) (folders, sharing, and a file a person adds).

## Summary

A person can list the project's files and add one. They cannot open one to read it, or change what it says: the file is in a folder only the broker touches. An application that lets a person keep notes beside their agents' work, a plan for the week on a research desk or a reply policy on a support desk, has nowhere to read the note from or save it to.

This RFC adds two calls:

- `GET /v1/files/text?path=` answers a text file's words.
- `PUT /v1/files/text` saves a Markdown file a person wrote or changed, making it when it is not there.

## Reading

`GET /v1/files/text?path=Notes/plan.md` answers `{"path": "Notes/plan.md", "text": "..."}`.

- The file is read through the broker, as every file is.
- It must be text, UTF-8, and at most one mebibyte. Anything else is refused with `invalid` and the reason.
- A file that is not there answers `not_found`.
- Reading is not recorded in the audit chain: it changes nothing. This is the same as listing a folder.

## Saving

`PUT /v1/files/text` with `{"path": "Notes/plan.md", "text": "..."}` answers `{"path": "...", "bytes": 123, "modified": 1794859200}`, the time in seconds since 1970, as a listing gives it.

- The path ends in `.md`: what a person writes here is Markdown, as what an agent saves is.
- A file already there is kept first under `.versions/`, with the time in its name, exactly as an agent's `knowledge_save` keeps it. Nothing a person or an agent wrote is lost to a save.
- The file is indexed at once, so an agent that may reach its folder finds the new words on its next search.
- The save is recorded as `files.file_saved`, with the file's size and digest and never what it says.
- No header is added. An agent's save gets a header naming the agent, the run and its trust; a person's words are the person's.

## Paths

The path names a file inside a folder: `Notes/plan.md`, never `plan.md` alone. Each part is a name the folders of RFC 0023 allow, so a path cannot leave the project's folder, and a name beginning with a dot is the store's own and is refused.

## Who may call

A person with their session, or a key with `files:write`. There is no `files:read` scope: listing needs none today, and a key that may add to the files may read them. A key without `files:write` reads no file's words.

Sharing is not consulted. Shares say what an agent may reach; a person of the project reaches every folder, as they already do when they list and add.

## Not in this RFC

- **Removing a file.** The store's backends have no removal, by design: agents cannot destroy files. A person removes a file in the folder itself for now. Moving a file to a kept place the index leaves out is the likely next step.
- **Files that are not Markdown.** A spreadsheet or an image is added whole with `POST /v1/files/upload` and is not edited here.
- **Two people saving at once.** The later save wins and the earlier one is the newest version under `.versions/`.
