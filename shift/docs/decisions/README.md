# Architecture Decision Records

Each ADR records one decision and why. Accepted ADRs are not edited; a new one supersedes it. Template: [0000-template.md](0000-template.md).

| # | Decision | Status |
|---|---|---|
| [0001](0001-record-architecture-decisions.md) | Record decisions as ADRs, designs as RFCs | Accepted |
| [0002](0002-go-as-implementation-language.md) | Go as the implementation language | Superseded by 0007 |
| [0003](0003-library-first.md) | A library first, on the application's own database | Accepted |
| [0004](0004-built-on-dbos.md) | Built on DBOS Transact, behind one package | Superseded by 0009 |
| [0005](0005-no-application-concepts.md) | No application concepts in the core; the gate and executor are the application's | Accepted |
| [0006](0006-the-engine-owns-its-pool.md) | The engine owns its connection pool | Superseded by 0009 |
| [0007](0007-rust-as-implementation-language.md) | Rust as the implementation language | Accepted |
| [0008](0008-a-scheduler-not-a-workflow-engine.md) | agent-shift schedules shifts; it is not a workflow engine | Accepted |
| [0009](0009-a-state-machine-on-postgres.md) | A state machine on the application's Postgres, without a workflow engine | Accepted |
