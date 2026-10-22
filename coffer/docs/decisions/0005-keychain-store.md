# ADR 0005: A macOS Keychain store, which may also put secrets

- **Status:** Accepted
- **Date:** 2026-10-14

## Context

An application that runs on a person's Mac needs somewhere for its secrets that is not a plaintext file and asks nothing of the person before the first run: no cloud account, no command-line tool. The Keychain is where Mac programs keep passwords. It encrypts items at rest, locks them when the user is logged out, and gives each item a list of programs that may read it without asking; any other program that asks makes macOS ask the user. The program that writes an item is on its list.

ADR 0002 says agent-coffer never writes a secret, and that people put secrets in a store with the store's own tools. For the Keychain, that rule defeats the store: an item written with Keychain Access or the `security` command lists that tool, not the application, so the application would be asked about on every read, and the `security` command could read it without asking.

## Decision

We will add `KeychainStore`, behind a `keychain` feature, on macOS only.

- **Secrets are generic passwords:** the service is the store's, one per application, and the account is the secret's name. The names `valid_name` accepts are the names it takes.
- **The store can put and remove secrets,** as well as read them. This refines ADR 0002 for stores whose access list names the program that writes: the application's own way of taking a secret from a person, such as a settings form, puts it with the store, so the item lists the application. `Coffer`, the broker, still never writes; agents never reach `put`.
- **Values are not cached;** every read asks the Keychain. Calls run on a blocking thread, because macOS may stop to ask the user.
- **`names()` reads attributes only,** never the data, for a check at start.
- **Errors name the secret and the Keychain's message,** never a value.

## Consequences

- On a Mac, an application can keep secrets out of plaintext files with no setup by the person.
- macOS knows a program by its code signature. A program signed with a developer identity keeps access across updates; an unsigned one, such as a debug build, is a new program after every build, and macOS asks the user again for each item until they allow it. The README says so.
- Other users of the Mac cannot read the items, and while the user is logged in, another program can read one only if the user allows it. A program that runs as the user can still ask, so a person who clicks "Always Allow" for a program they do not know gives the secret away; that is outside what a store can prevent.
- The tests use the login Keychain of whoever runs them, under a service of their own, and remove what they put. They run on macOS only.
