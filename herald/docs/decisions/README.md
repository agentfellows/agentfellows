# Architecture Decision Records

Each ADR records one decision and why. Accepted ADRs are not edited; a new one supersedes it. Template: [0000-template.md](0000-template.md). Designs still being decided are in [../rfcs](../rfcs/README.md).

| # | Decision | Status |
|---|---|---|
| [0001](0001-record-architecture-decisions.md) | Record decisions as ADRs | Accepted |
| [0002](0002-an-outbox-in-the-applications-transaction.md) | The application says what happened, in its own transaction; agent-herald says how and when | Accepted |
| [0003](0003-channels-behind-one-trait.md) | Channels behind one trait, ntfy first | Accepted; first adapter superseded by 0004 |
| [0004](0004-a-feed-channel-first.md) | A feed channel first, read by the application's own clients | Accepted |
