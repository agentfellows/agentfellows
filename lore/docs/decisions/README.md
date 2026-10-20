# Architecture Decision Records

Each ADR records one decision and why. Accepted ADRs are not edited; a new one supersedes it. Template: [0000-template.md](0000-template.md). Designs still being decided are in [../rfcs](../rfcs/README.md).

| # | Decision | Status |
|---|---|---|
| [0001](0001-record-architecture-decisions.md) | Record decisions as ADRs | Accepted |
| [0002](0002-the-agent-proposes-the-application-labels.md) | The agent proposes; the application labels and decides | Accepted |
| [0003](0003-two-stores-behind-one-trait.md) | Two stores behind one trait: Postgres and SQLite | Accepted; forcing row-level security superseded by 0005 |
| [0004](0004-full-text-search-first.md) | Full-text search first; embeddings and graphs optional | Accepted |
| [0005](0005-row-level-security-binds-the-application.md) | Row-level security binds the application's role, not the owner | Accepted |
