# RFC 0052: A project's skill library

**Status:** Proposed and built, 2026-11-27. Builds on [RFC 0040](0040-an-agents-skills.md) (an agent's skills) and [RFC 0043](0043-a-runs-own-tools-and-skills.md) (a run's own tools and skills).

## Summary

Today a skill lives only in the project's files, `Skills/<name>/`, and the server reads it there when a run starts. This RFC adds a second home: the project's skill library, kept by the server itself. An application puts a skill there with `PUT /v1/skills/{name}`, its files in the request, and every save is a new version that never changes. A run is given the library's version of a skill when there is one, and the project's files otherwise, so nothing changes for a project that does not use the library.

## Why

Some applications keep skills as software they install, not as documents people write. A research desk might install `source-check` from a catalog, with a lock file saying which release it came from, and update it when a new release is out. That application keeps the installed copy in its own folder, managed by its package tool. Writing it into the project's files as well would mean two copies to keep in step, and a person who edits the copy in the files would be overwritten by the next update without being told.

The application cannot instead send the skills with each run, because many runs are not asked for by it: a schedule, a room or a brief wakes the agent, and the server starts the run on its own. The skills have to be in the server already.

The project's files may also live somewhere a run cannot always read quickly, such as a folder synced from a cloud drive. A skill in the library is in the server's own database and needs no file store at all.

## Design

1. **A skill's versions.** The library keeps, for each project and skill name, versions numbered from 1. A version holds the skill's files: each a path inside the skill, its bytes and its SHA-256. A version never changes once saved. Removing a skill is a version too, one with no files, so the history says when it went. The tables are `agent_runtime.skill_versions` and `agent_runtime.skill_version_files` (schema version 49).
2. **Saving.** `PUT /v1/skills/{name}`, scope `agents:write`, with `{files: [{path, text} | {path, base64}], source?, expect_version?}`.
   - The name follows RFC 0040's rule. A path is relative, uses `/`, has no part that is empty, `.` or `..`, and no part starting with `.`. `SKILL.md` must be one of the files. No path is given twice.
   - RFC 0040's limits hold: at most 100 files, none over 1 MB and none empty, at most 5 MB together. The request may be at most 8 MB.
   - `source` is the application's own note of where the skill came from, such as `catalog:source-check@1.2.0`, at most 300 characters. The server keeps it and never reads it.
   - `expect_version`, when given, must be the skill's current version, or 0 for a skill not in the library; otherwise the answer is 409. An application that installs from a lock file can say exactly which version it is replacing.
   - When the files and `source` are the same as the current version's, no version is made and the answer says `unchanged: true`. An application may save every skill it holds each time it starts without growing the history.
   - It answers `{name, version, files: [{path, bytes, sha256}], source, created_at, unchanged}`, 201 for a new version and 200 for an unchanged one.
3. **Reading.** `GET /v1/skills`, scope `agents:read`, lists each skill the library holds now: `name`, `version`, `files` (how many), `bytes`, `source` and `updated_at`. `GET /v1/skills/{name}` answers its current version as `PUT` does, and `?version=n` an earlier one. A skill that was removed is 404 for its current version and readable at its earlier ones.
4. **Removing.** `DELETE /v1/skills/{name}`, scope `agents:write`, saves a version with no files. It is refused with 409 while any agent names the skill in its current settings, so no agent is left naming a skill that would fall back to the project's files without anyone deciding so. The application changes those agents first.
5. **A run's skills.** When a run starts, each skill it is given is looked up in the library first. When the library has a current version, the run is given that version's files; otherwise the skill is read from the project's files as RFC 0040 says. A run whose skills all come from the library needs no file store.
   - The run keeps the version it was given. A skill saved again while the run is going changes nothing for it: its session fetches the files of the version it started with.
   - The limits on a run's skills together (100 files, 5 MB) count both homes.
   - `run.skills_given` keeps `skills`, the names, and adds `from`, where each came from: `{name, from: "library", version}` or `{name, from: "files"}`, with the files' paths, sizes and digests as before.
6. **Recorded.** `skill.saved`, with the name, the version, `source` and each file's path, size and digest, never what it says. `skill.removed`, with the name and the version.
7. **Trust.** A library skill is the project's own, as a skill in its files is: giving it does not mark the run as having read outside content.
8. **Agents name skills as before.** `skills` in an agent's settings and on `POST /v1/runs` stay names. The server does not check that a named skill exists when the settings are saved, as it does not today; a run whose skill is in neither home ends as `error` before its session is asked for.

```mermaid
flowchart LR
  App[Application] -- "PUT /v1/skills/source-check" --> Lib[(Skill library)]
  People[A person] -- "PUT /v1/files/text" --> Files[(Project's files: Skills/)]
  Run[A run starts] --> Look{In the library?}
  Look -- yes --> Lib
  Look -- no --> Files
  Lib --> Session[Session: /skills, read-only]
  Files --> Session
```

## What is not in this RFC

Installing skills from a catalog or a git address, lock files and updates: that is the application's work, with whatever package tool it uses. Pruning old versions, since a skill is small and its history is short. A person editing a library skill through the server: the library is written by the application, which decides who may change what.
