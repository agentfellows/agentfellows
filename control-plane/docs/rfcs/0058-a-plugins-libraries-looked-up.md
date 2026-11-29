# RFC 0058: A plugin's libraries looked up for known vulnerabilities

**Status:** Accepted and built, 2026-11-29. Builds on [RFC 0056](0056-scanning-a-plugin.md) (scanning a plugin).

## Summary

A plugin's scan reads the libraries its dependency lists name at an exact version and asks an OSV server which have known vulnerabilities. Each one that has becomes a check, naming the library, its version and the vulnerabilities' ids. The scan's `libraries` lists what was looked up.

## Why

RFC 0056 noted a dependency list and left it there: a person deciding whether to trust a plugin with scripts could see that it depends on libraries, but not whether one of them has a reported problem. OSV, the open vulnerability database, answers exactly that for every common ecosystem, from a name and a version.

## Design

1. **What is read.** `requirements.txt` and `pyproject.toml` (a requirement pinned with `==`), `package.json` (`dependencies`, `devDependencies` and `optionalDependencies` given as one version), `package-lock.json` (every package's version), `Cargo.lock` (every package from a registry) and `go.mod` (each `require`). A library given as a range, `^1.2` or `>=2`, has no one version to ask about, and is not looked up. At most 500 libraries are asked about for one plugin.
2. **What is sent.** One `POST /v1/querybatch` to the OSV server with each library's ecosystem (`PyPI`, `npm`, `crates.io`, `Go`), name and version, and nothing else: no file, project or person. It is waited for 15 seconds.
3. **What a scan says.** Each library with vulnerabilities is a `check` of the kind `vulnerable_library`, at its file and line when the list has lines, naming up to five ids and how many more. Each list's `libraries` note says how many were looked up, or why none were: the server looks nothing up, or OSV could not be reached. The scanner is `agentfellows-scan 2`.
4. **Where.** Every install and update plan's scan, a plan made again on apply, and `GET /v1/plugins/{name}/scan`.
5. **The server's setting.** `FELLA_OSV_URL` names the OSV server, `https://api.osv.dev` when unset; `off` looks nothing up, for a machine that must not reach it. The library's `plugins::Home::osv` is the same, `None` in tests and in `Home::temporary`.

## What this does not do

It does not judge whether a vulnerability matters to the plugin, pick a fixed version or change the plugin. OSV lists what has been reported; a library it does not know is not proof of safety, and a range not looked up may resolve to a vulnerable version. As with the rest of the scan, the result is advice beside the person's own reading.
