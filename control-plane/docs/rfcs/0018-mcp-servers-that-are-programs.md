# RFC 0018: MCP servers that are programs

**Status:** Accepted, 2026-11-06, built.

## Summary

RFC 0013 step 4 made an MCP server a connection, reached over Streamable HTTP with a person's sign-in. Most MCP servers people publish are not services but programs: a command that speaks MCP over its standard input and output, such as the files server, `npx -y @modelcontextprotocol/server-filesystem@2.2.0 /Users/me/Brand`. RFC 0013 chose that the broker starts such a program, with the connection's secrets in its environment, added only by a person, and in a sandbox later. This RFC builds it, with the sandbox from the start.

## Why the sandbox is not later

The broker is the only program that reads keys. It takes the server's requests on a Unix socket in a directory only its own user may open, and its keys are in a file or the Keychain under that user. A program it started plainly would run as that user: it could open the socket, read the key file or ask the Keychain, and every promise the broker makes would hold only while each program a person adds is honest. A program from a package registry is someone else's code.

## The sandbox

On macOS each program runs under a Seatbelt profile (`sandbox-exec`), made for it by `agent_armory::program::profile`:

1. **The user's home is denied,** but for the folders a person gave the program to read, the folders it may change, the folder its own command is installed in (a version manager's may be inside the home), and the names of the folders above each of those, by metadata alone, so resolving a path works and their contents stay closed.
2. **Writes are denied** but to the folders it may change, its own home and a few devices such as `/dev/null`.
3. **The Keychain is denied,** its service and its files.
4. **The network is off,** or, when a person turned it on, the internet without this machine: no address of `localhost` and no Unix socket but the system's name resolver.
5. **The paths never to be reached come last,** so no folder a person gives can open them: the keys, the broker's socket, the databases.

Its environment is cleared: a `PATH` of its command's folder and the system's, a `HOME` and `TMPDIR` of its own, and the variables a person gave it, never `PATH`, `HOME`, `TMPDIR` or a loader's. A machine without `sandbox-exec` does not run programs.

## A person's choices

A program is a command and its arguments, its environment variables (values that may be keys, never shown), its folders to read, its folders to change, and the network on or off, off at first. A command through a package runner (`npx`, `bunx`, `pnpm dlx`, `uvx`) must name an exact version, `name@1.2.3` or `name==1.2.3`, so the code that runs is the code a person chose (`agent_armory::program::check`). Only a person may add or change one, and a change waits as RFC 0013's do.

## Tools, calls and runs

The program's tools are listed and proposed as a remote server's are (RFC 0013): a level from each tool's annotations, off until a person keeps it, a changed tool waiting again. The broker starts a run's own copy at the run's first call and stops it when the run ends, so nothing one run leaves in a program's memory reaches the next; listing tools starts a short-lived copy. Its errors are kept for its log. Limits and audit are a connection's (RFC 0016).

## Not in this

- Programs that need a window or the screen.
- A catalogue of known programs with their commands filled in.
- Linux, whose sandbox would be its own step.

## Exit criteria

1. **The transport and the sandbox.** `agent_armory::program` starts a program under its profile, initializes it, lists its tools and calls one. Exit: a test program reads a folder it was given and not the one beside it, nor a file named never to be reached inside a given folder; writes only where it may; cannot reach a Unix socket or a port on this machine, with the network off or on; has only the environment given; and the published files server runs through `npx` (a test run by hand). Built.
2. **The broker runs a run's copy.** Exit: a run's call to a kept tool of a program is answered; its copy stops when the run ends. Built: `Broker::perform_program` redeems the run's grant for the program's own key, `mcp_program`, a random value the program never sees, so a call needs a live grant even with no environment, and for each of its environment's keys; it starts the run's copy at its first call, in `FELLA_PROGRAMS_DIR` (default `~/.local/share/fella/programs`), the same copy answering every call after; every value is scrubbed from each answer. A sweep every 15 seconds stops each copy whose run holds no live grant, so Stop and a run's end both stop it. `~/.fella`, `~/.config/fella`, the socket's folder, the secrets file and the paths in `FELLA_PROGRAMS_NEVER` are never reached.
3. **The server keeps programs.** A program is a connection of its project with its command, folders, network and environment, audit events for adding and removing it. Exit: a command without an exact version is refused. Built: `POST /v1/mcp-programs`, a passkey's person's, schema version 28's `mcp_programs`, `mcp.program_added` with the command, folders, network and the environment's names; `GET /v1/mcp-servers` shows each program; removing it stops its copies and forgets its keys. Changing a program in place is later: it is removed and added again, its tools proposed off again.
