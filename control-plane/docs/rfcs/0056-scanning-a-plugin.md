# RFC 0056: Scanning a plugin

**Status:** Accepted and built, 2026-11-29. Builds on [RFC 0053](0053-a-projects-plugins.md) (a project's plugins) and [RFC 0055](0055-trusting-a-repositorys-plugin.md) (trusting a plugin from a repository).

## Summary

Every plan to install or update a plugin carries a scan of the release's files, and an installed plugin can be scanned again. The scan is pattern checks written into the server: characters that hide text, words that try to steer the model, secrets left in files, risky commands, scripts and programs, long encoded blocks, the sites the files name, dependency lists, and files it could not read. It is advice for a person deciding whether to add or trust a plugin, never a decision: nothing is refused, installed or trusted because of it.

## Why

RFC 0055 lets a person trust a plugin from any repository once they have checked it. A person who does not read code cannot check much alone. A list of the few lines worth reading, each with its file and line, makes their check quicker and better. The server already holds every file of the release while it plans, so scanning there costs one read and covers every application.

## Design

1. **A scan** (`agentfellows-scan 1`) reads each file of at most 512 KiB as text, hidden files too but a repository's `.git`, and answers each finding with its level, `check` (worth reading before trusting) or `note` (worth knowing), its kind, file, line and a sentence saying what was found. Checks come first; at most 20 of a kind are listed and the rest counted in `more`.
2. **Checks:** `hidden_text` (zero-width, bidirectional and tag characters), `instruction` (phrases such as "ignore previous instructions" or "do not tell the user"), `secret` (private keys and the shapes of common cloud, GitHub, Slack and model keys) and `risky_command` (a download piped to a shell, decoded text run, deleting from the top of the disk or the home folder). **Notes:** `runs_code` (scripts and programs by their names), `encoded` (a run of 200 or more base64 letters), `address` (each site named, once), `libraries` (dependency lists, not yet looked up for known vulnerabilities) and `not_read` (a file too large or not text).
3. **A plan's `scan`** is the release's, for an install or an update; a removal or a change of trust alone has none.
4. **`GET /v1/plugins/{name}/scan`** (`plugins:read`) scans an installed plugin's skills as the project's workspace holds them.

## What this does not do

It does not run anything, look libraries up in a vulnerability database or judge what a plugin is for. An application shows the scan with what it is: checks that can miss real problems and flag harmless things, beside the person's own reading.
