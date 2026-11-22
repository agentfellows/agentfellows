# RFC 0040: An agent's skills

**Status:** Proposed and built, 2026-11-22. Builds on [RFC 0022](0022-files-given-with-a-task.md) (files given with a task, fetched the same way), [RFC 0023](0023-a-projects-files.md) (a project's files) and agent-workspace's RFC 0023 (a session's skills).

## Summary

A skill is know-how in the open skill format: a folder holding a `SKILL.md`, which starts with the skill's name and one line saying when to use it, then its body, and any files beside it. A research desk might keep `source-check`, how a fact is checked before it is filed; a support desk `reply-tone`. An agent's settings name the skills it may load. When its run starts, the server reads each from the project's files and gives it to the run's session, which mounts it read-only. The harness lists every skill's name and line to the model and reads a body only when the task needs it, so know-how written once costs little until it is used, and no run can change what the next one will follow.

## Design

- **Where skills are kept:** the project's files, `Skills/<name>/`, each with `Skills/<name>/SKILL.md`. People write and change them as any file, through `PUT /v1/files/text`; what was there is kept under `.versions/`, which is never given.
- **An agent names them:** `skills` in its settings, at most 20, each a name of a-z, 0-9 and single hyphens (the open format's rule), none twice. Other names are refused with 400.
- **When its run starts,** each named skill's files are read through the broker, in the order named and by path within each, leaving out hidden files and folders. A skill with no `SKILL.md`, a file that cannot be read, more than 100 files, one over 1 MB or more than 5 MB together end the run as `error` with the reason, before its session is asked for. An empty file is left out.
- **The session is given them:** the manifest's `skills`, each file's path under `/skills`, size, digest and address, `<server>/v1/runs/<id>/skills/<n>`, with the token the run's inputs are fetched with; agent-workspace fetches each before the sandbox starts, checks it and mounts it read-only.
- **`GET /v1/runs/{id}/skills/{n}`** answers the file's bytes, only with that token and only while the run is running. The files the run was given are kept on it, `skill_files`, so the place `n` is the one its manifest named.
- **Recorded:** `run.skills_given`, the skills' names and each file's path, size and digest, never what it says.
- **Trust:** a skill is the project's own file, so it does not mark the run as having read outside content, as a file given with the task does.

## What is not in this RFC

Skills an application gives one run in place of its agent's, skills an agent writes, and which agent should have which skill: that is the application's choice.
