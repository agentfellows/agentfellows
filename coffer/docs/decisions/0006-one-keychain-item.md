# ADR 0006: A bundled Keychain store: every secret in one item

- **Status:** Accepted
- **Date:** 2026-10-15

## Context

ADR 0005 keeps one Keychain item per secret. macOS gives a program access to an item by the program's code signature. A program signed with an Apple developer identity keeps access across updates; any other is known by the exact build (its cdhash), and after a rebuild that changes it, macOS asks the user again for every item it reads. A self-signed identity does not help: macOS still keys such a program on the build, and a signature it does not trust makes reads fail without asking. So an unsigned program in development asks once per secret after every rebuild, and the questions grow with the number of secrets.

## Decision

We will let `KeychainStore` keep every secret in one item, with `KeychainStore::bundled(service)`.

- **One item,** the account `agent-coffer-bundle` under the store's service, holds `name = value` lines, read with the file store's parser. macOS asks about one item, however many secrets there are.
- **A read reads the item and takes one secret from it;** values are still not cached. `names()` reads the item too, so in this layout it may cause macOS to ask.
- **A change is read, changed and written back whole,** behind a lock, so two changes at once in one program do not lose one. A value is one line without spaces at either end, as the bundle's lines need.
- **Removing the last secret removes the item.**
- **`bundle_items()` moves secrets kept one item per secret into the bundle** and removes those items, for an application changing layout. macOS asks once per item moved, the last time.
- One item per secret stays the default, `KeychainStore::new`.

## Consequences

- An unsigned program asks once per rebuild that changes it, not once per secret. A program signed with an Apple developer identity asks only once, whichever layout it uses.
- The Keychain's per-item access lists can no longer let one program read some secrets and not others in the same store. Use two stores under two services where that matters.
- Every read decrypts the whole bundle in memory for a moment, held as a `Secret` and overwritten when dropped.
