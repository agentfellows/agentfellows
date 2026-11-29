# RFC 0034: Memory a person can read

**Status:** Proposed, 2026-11-17; built, steps 1 to 5. Builds on [RFC 0014](0014-conversations.md) (conversations, core notes), [RFC 0020](0020-a-projects-knowledge.md) (a project's knowledge), [RFC 0029](0029-a-person-reads-and-changes-a-text-file.md) (a person reads and changes a text file) and [RFC 0031](0031-a-projects-notes.md) (a project's notes).

## Summary

A run is given a memory pack today: records picked by matching words against the task, from a store nobody reads as a whole. A person cannot see what an agent knows, correct it in one place, or tell where a wrong belief came from. Every product we compared in late 2026 has moved to memory a person can open and edit.

This RFC moves agent memory to something a person reads:

- **The profile** is the member's core notes, as now: at most 2,000 characters, always in the prompt. A member's change to it waits for a person unless the project lets that member write it.
- **Notes are Markdown files in the member's own folder,** under `Memory/`. An index, one line a file, is always in the prompt; the member opens a file when it needs it, with the file tools it already has. The files are the original; what the memory library keeps is made from them.
- **Changes that need a person wait as proposals,** carried out when approved: a change to the profile, to the project's notes, or a note that came from outside content.
- **A pass once a day** for each member proposes changes and never makes them.
- **Memory can be switched off** for a member, and **a run can be private,** leaving nothing in memory.
- **Before a long conversation is folded,** the member gets one quiet turn to save what matters.

Nothing grows in the prompt with time: the profile and the index are bounded, and the rest is opened on demand.

## 1. Changes that wait for a person

A library tool is today either called or refused. It may now be proposed, as a connector's action is, and carried out on approval.

- `core_notes_set` is proposed instead of refused when the run is tainted (it read outside content or was given untrusted memory), and when the tool is in the member's `ask_first`. An application that wants every change to the profile to wait puts `core_notes_set` in `ask_first`.
- `project_notes_set {text}` is a new library tool: a member proposes a change to the project's notes. It always waits (`needs_approval`), whatever the run read.
- `note_save` (section 2) is proposed when the run is tainted.

On approval, `proposals::carry_out` runs the library tool for the member, recorded as done by the member and approved by the person who decided. The proposal keeps the text before the change in its result, so a person reading it later sees what was replaced. A proposal for a profile or notes that changed since it was made is still carried out: the person approved the text they saw. These proposals are decided with a person's session, never an API key: the same session may already write the notes itself, so a passkey would guard nothing more.

## 2. Notes as files

A member's notes live in `Agents/<name>/Memory/` in the project's knowledge store (RFC 0020): plain Markdown, one subject a file, named by the member, such as `preferences.md`, `customers.md` or `how-we-post.md`.

- **The index** is in every run's prompt after the profile, under `## Your notes`: one line a file, its path, its first heading or first line, and the day it last changed. At most 60 files are listed, newest first; the rest are named as a count. A member with no notes has no index.
- **The member reads a note** with `knowledge_read`, which it has whenever it has notes. **It writes one** with `note_save {name, text}`: the whole file replaced, its first line a heading. The server adds the date to each line the member adds, `(2026-11-17)`, unless the line has one, so facts carry their dates. A run may save at most 5 notes.
- **`memory_remember`** stays for members whose prompts name it: a fact, a lesson or a preference becomes a dated line added to `facts.md`, `lessons.md` or `preferences.md`.
- **History.** Every save keeps the earlier file under `.versions/`, as RFC 0029 does. Two new calls read it: `GET /v1/files/versions?path=` lists a file's earlier copies with their times, and `GET /v1/files/text?path=&version=` reads one. `POST /v1/files/restore {path, version}` puts an earlier copy back as a new save, so an undo is itself undone.
- **Putting aside.** `POST /v1/files/move {from, to}`, person only, moves a file within the store; the earlier copies move with it. Nothing is deleted. An application puts a note aside by moving it to a folder of its choosing.
- **A file shared with a member.** A share may name a file, not only a folder, so a person lets a member read one note. The member's prompt lists the notes shared with it this way, under `## Notes shared with you`.
- **Where the records go.** On the first start after this step, each member's trusted facts, lessons and preferences are written once into those three files, dated by when each was written; the records stay in the memory library, marked as moved. Episodes stay records: they are the member's log of past runs, recalled with `memory_recall`, not notes.
- **The pack** no longer holds records picked by matching words. A run with no conversation is still given its thread's newest episodes, as now.
- **No store.** A project without a knowledge store keeps today's pack, and `note_save` answers that there is no store yet.

## 3. Memory off, and private runs

- **A member's `memory` setting,** `on` (the default) or `off`. Off: no index, no episodes written, no memory tools and no daily pass. The profile is still given: a person wrote it.
- **A private run,** labelled `private`: it may read memory, but writes no episode and no pack log, is never folded into a summary, and is part of no conversation but other private runs of its thread; the tools that keep something (`memory_remember`, `memory_forget`, `note_save`, `core_notes_set`, `project_notes_set`) are refused, not even proposed; the run's record, costs and audit entries stay, because the audit chain only grows. An application keeps a chat private by labelling each of its runs.

## 4. A pass once a day

For each member with memory on and runs since its last pass, the worker asks once a day for a run labelled `memory-pass`, on the project's cheapest tier, counted in the member's budget, never while another of its runs is going.

- **It is given** its profile, its index, the project's notes, and the episodes and conversation summaries since the last pass.
- **Its only tools** are `knowledge_read` and four that propose: `note_save`, `core_notes_set`, `project_notes_set` and `note_forget {name, why}`, which puts a note aside in `Put aside` of the member's notes, never deleting it. Each waits for a person, decided with their session.
- **It is looked for** every ten minutes; a pass is due when the member's last was over 24 hours ago, it has ended a run since that is not private, not a summary and not a pass, and none of its runs is going. The time is stored (`memory_passes`), and a pass refused, such as with the day's budget spent, waits for the next day. A pass writes no episode.
- **Auto-accept.** A member's `memory_auto` setting, off by default, lets its pass's proposals be carried out at once when nothing in the pass came from outside content. A proposal from outside content always waits.
- The time of the last pass is stored, so a restart does not run it twice.

## 5. Before folding, and after a room

- **The quiet turn.** When a conversation's older exchanges are about to be folded into a summary, the server also asks for a run labelled `save:<thread>`, given the exchanges that are falling out, with `knowledge_read`, `note_save`, `memory_remember` and `core_notes_set` only, `core_notes_set` asking first as the member's `ask_first` says. It reads the same exchanges as the summary run, so neither waits for the other. It writes no episode, and what it keeps after outside content waits for a person. A member whose memory is off, and a private conversation, have none.
- **A room's summary.** When a room has been quiet for 6 hours after new messages, a summary run of its lead, or of the member that answered most, writes `Shared/Rooms/<room>.md`, a short account of what was decided; the run is given no tools, and the server writes its answer to the file when it ends, a room's file kept by its title (`room_summaries`, schema 41). Rooms are looked at every ten minutes, and only in a project that keeps files. Amended on 2026-11-29: the summary is written to the shared folder itself, as `Shared/Room - <room>.md`, so a room's account sits beside the files people share rather than one folder down.

## 6. Taking memory out and bringing it in

`GET /v1/agents/{id}/memory/export` (`memory:read`) answers the member's profile and every note under its `Memory/` folder, put-aside ones too, without the server's headers, as `{profile, files: [{path, text}]}`, each path inside the folder. `POST /v1/agents/{id}/memory/import`, a person's only, with the same shape replaces the profile when given and writes each note as the person's save, the one there kept as a version; at most 500, and every path is checked before anything is written. An application turns it into a folder or a zip.

## Steps

1. Changes that wait: library proposals carried out, `project_notes_set`, `core_notes_set` proposed when tainted or asked first.
2. Notes as files: the index, `note_save`, dated lines, history and restore, move, a file shared, the records written once into files.
3. Memory off, and private runs.
4. The daily pass, and auto-accept.
5. The quiet turn, a room's summary, export and import.

Each step is its own pull request, and each keeps the server working for a project that has not moved.

## Not in this RFC

- **Search by meaning.** Search stays by word until a miss is measured.
- **Erasing a private run's words.** A private run leaves nothing in memory; its record stays, as every run's does.
- **Skills.** They are not memory.

## As built

- **Moving a file** is not a person's alone: a key with `files:write` may move one too, recorded as the key, because an application puts a note aside for the person who asked it to. Nothing is deleted either way.
- **Reading files** takes the scope `files:read`, added on 2026-11-19, or `files:write`; before, any key could list the files and only `files:write` could read a file's words.
