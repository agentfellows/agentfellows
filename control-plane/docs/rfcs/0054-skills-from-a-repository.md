# RFC 0054: Skills from a repository

**Status:** Accepted and built, 2026-11-29. Builds on [RFC 0053](0053-a-projects-plugins.md) (a project's plugins) and [RFC 0052](0052-a-projects-skill-library.md) (a project's skill library).

## Summary

Most skills people share are not packs: they are a folder holding a `SKILL.md`, alone in a repository or one of many under `skills/`. RFC 0053 takes a repository only when it holds a Tuff pack or a Claude Code plugin, and takes loose skill folders only from an archive with a fingerprint the application checked. This RFC lets a git source name skill folders, as an archive's source already can, so an application installs a skill a person found by pasting its address. It also lets an application show the library as a person needs to see it: each skill's line and the plugin it came with, and a file of a skill read as text.

## Why

A research desk's owner finds a skill for writing release notes in someone's repository, at `skills/release-notes`. The desk wants to offer "add this skill" with the address alone. Today it would have to download the repository itself, write a pack and give it to the server as a local archive, or ask the skill's author to publish a pack. The server already writes a pack from an archive's folders; doing the same from a checkout is the same work with `git` in front of it. The skill then has everything a plugin has: a plan read before anything is written, updates when the repository moves, removal that cannot leave an agent naming a skill that is gone, and untrusted handling, since nobody checked the next commit.

Showing that skill afterwards needs the library to say what each skill is for and where it came from. `GET /v1/skills` lists names, versions and sizes; an application that wants each skill's line reads nothing it can parse, since a version lists its files without their bytes.

## Design

1. **A git source may name skill folders.** `{git: {url, ref?, paths}}`: `paths` are folders from the repository's top, each holding a `SKILL.md`, such as `skills/release-notes`, or `.` for a skill at the top. With `paths`, the server checks the repository out at `ref` (a tag, branch or commit) or its default branch, never looking up a release tag, and writes a pack named `plugin/<name>` of those folders, as it does for an archive's `paths`. `name` is required; `path` is not taken with `paths`. A skill's id is its folder's last part, or the plugin's name for `.`. A folder with no `SKILL.md` is refused, naming the folder.
2. **Its fingerprint is the commit.** The plan's `source_fingerprint` is `git:<commit>`, and the pack's version names the commit (`0.0.0-g<first twelve digits>`), so each commit is a release of its own. An update looks the repository up again: at the same commit it makes no plan; at a later one it plans what changed. Applying checks the repository out again, so a branch that moved since the plan comes back as 409 `changed`, as for any git source. Like every git source, it is never trusted.
3. **The library says more.** Each skill `GET /v1/skills` lists carries `description`, its `SKILL.md`'s front-matter line or null, and `plugin`, the installed plugin that holds it or null.
4. **A file can be read.** `GET /v1/skills/{name}/file?path=SKILL.md&version=` answers `{path, text}`: one file of the current version or of `version`, as text. 404 when the skill, the version or the file is missing; 400 when the file is not UTF-8. Scope `agents:read`, as `GET /v1/skills/{name}`.

The Rust client mirrors them: `PluginSource::Git` gains `paths`, `LibrarySkill` gains `description` and `plugin`, and `skill_file(name, path, version)` answers a `SkillFileText`. The SDK's types are regenerated from `openapi.json`.

## Decided in building

- The pack writer is one function for archives and repositories; an archive's `paths` keep their rules (each folder named for its skill), and `.` is a repository's alone.
- The commit in the version, not three numbers: a repository of loose skills has no releases, and a version Tuff can tell apart per commit keeps every update planned as one.
- A plugin's skill is found by the plugin record that lists it, as `plugin_owned` finds it, not by the version's `source`, so a skill taken over by a plugin is listed as its.
