# Architecture Decision Records

Each ADR records one decision and why. Accepted ADRs are not edited; a new one supersedes it. Template: [0000-template.md](0000-template.md). Designs still being decided are in [../rfcs](../rfcs/README.md).

| # | Decision | Status |
|---|---|---|
| [0001](0001-record-architecture-decisions.md) | Record decisions as ADRs | Accepted |
| [0002](0002-parts-are-data-run-in-the-foreground.md) | Parts are data, each run in the foreground under one supervisor | Accepted |
| [0003](0003-the-operating-system-keeps-the-supervisor-alive.md) | The operating system keeps the supervisor alive: a launchd agent on macOS | Accepted |
| [0004](0004-updates-switch-whole-versions.md) | Updates switch a link between whole versions; the application's steps are commands | Accepted |
| [0005](0005-fella-is-the-command-line.md) | fella is AgentFellows' command line: the supervisor stays parts as data; `fella skills`, `fella plugins` and later commands call `/v1` through `agentfellows-client`, finding the server in `app.env` | Accepted |
| [0006](0006-processes-not-parts.md) | A process, not a part: `[[process]]` in `fella.toml`, and the word everywhere fella shows it | Accepted |
