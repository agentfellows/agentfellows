# RFCs

Designs still being decided. When one is accepted, its decisions are recorded as ADRs in [../decisions](../decisions/README.md).

| # | Proposal | Status |
|---|---|---|
| [0001](0001-first-version.md) | The first version: parts file, supervisor, status, logs, login on macOS | Accepted; built |
| [0002](0002-updates.md) | Updates: whole versions side by side, the application's steps as commands, and back on failure | Accepted; built |
| [0003](0003-a-command-before-start.md) | A command before start: `[start] before` runs before any part, each time the supervisor starts, and may rewrite the parts file, which is read again | Accepted; built |
| [0004](0004-a-new-system.md) | A new system: `fella init DIR` writes the parts file, the database, the settings and the keys of a new AgentFellows system | Proposed and built |
