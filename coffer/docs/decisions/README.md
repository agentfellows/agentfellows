# Architecture Decision Records

Each ADR records one decision and why. Accepted ADRs are not edited; a new one supersedes it. Template: [0000-template.md](0000-template.md).

| # | Decision | Status |
|---|---|---|
| [0001](0001-record-architecture-decisions.md) | Record decisions as ADRs | Accepted |
| [0002](0002-a-broker-not-a-vault.md) | A broker, not a vault: agents never hold secrets | Accepted |
| [0003](0003-the-file-store-first.md) | The file store first, managed stores next | Accepted |
| [0004](0004-google-secret-manager-store.md) | A Google Cloud Secret Manager store, signed in without key files | Accepted |
| [0005](0005-keychain-store.md) | A macOS Keychain store, which may also put secrets | Accepted |
| [0006](0006-one-keychain-item.md) | A bundled Keychain store: every secret in one item | Accepted |
| [0007](0007-the-file-store-puts-too.md) | The file store may put and remove secrets too | Accepted |
