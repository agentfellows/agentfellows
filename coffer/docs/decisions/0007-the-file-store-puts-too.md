# ADR 0007: The file store may put and remove secrets too

- **Status:** Accepted
- **Date:** 2026-10-24

## Context

ADR 0005 let the Keychain store put and remove secrets, because an item written by any other program would make macOS ask about the application at every read. The file store was left to be edited by hand.

An application server running on Linux, or in a container, has the file or Google Secret Manager as its stores. Such a server takes a key from a person through its own API, as a Mac application takes one through a settings form, and hands it to the one program that reads secrets. With the file edited by hand only, that person needs a shell on the machine to give the application a key, and the application's tests cannot put one on any machine but a Mac.

## Decision

`FileStore` gets `put` and `remove`, as `KeychainStore` has them.

- **One line changes.** `put` replaces the value of the secret's line or adds a line at the end; `remove` takes its line out. Comments, blank lines and the other secrets stay as they were.
- **The file is checked first,** as a read checks it: one others can reach, or that is malformed, is refused, not rewritten.
- **The whole file is written beside it and moved over it,** made with mode 600, so a reader sees the old file or the new one and never half of either; a missing file is made the same way. A lock in the store keeps two changes from the same process from losing one of them.
- **A value must read back as it was put:** one line, with no spaces at either end, as for the Keychain.
- `Coffer`, the broker, still never writes, and agents never reach `put`.

## Consequences

- A server can take a key from a person on any machine where it keeps a file store, and tests can put keys on Linux.
- Two processes writing the same file at once can still lose one change. A server keeps one program that writes, its broker, so this does not arise there.
- The file is still plaintext at rest (ADR 0003); writing it from the application changes nothing about who can read it.
