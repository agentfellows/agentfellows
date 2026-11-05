# RFC 0017: A connection signed in with another

**Status:** Accepted, 2026-11-05, built.

## Summary

A project may keep one connector more than once, as named connections (RFC 0009), each with its own keys. Some services need one sign-in for many places: one Google account, and a Drive folder for each team. Signing in once for every folder is tedious and leaves as many copies of the same account's tokens. This RFC lets a connection use the keys of another connection of its connector, its settings and tools kept its own, and make the place it needs, such as its folder, with that sign-in.

## Using another connection's keys

`POST /v1/connections` takes `keys_from`, the name of a connection of the same connector whose keys are its own; a connection that itself uses another's is refused, so keys are never more than one step away. The connection's name is kept in `connections.keys_from` (schema version 27). Everywhere a key is named for a connection, the run's grants, the broker's calls, a key's check and the keys listed as set, it is named under the connection it comes from (`Connection::keys`). Its settings, such as its folder, its tools, its actions' switches and its limits stay its own, so `marketing_drive.files` lists the Marketing folder with the first connection's tokens.

Its keys are changed only where they are kept: putting or removing one through it is refused, naming the connection to change them on. Signing in from it renews that connection's sign-in, the same account, while what is chosen in a picker is kept with it. A sign-in that stops working lapses once, on the connection holding it, and every connection using it lists the lapse. Removing it leaves the keys; removing a connection whose keys others use is refused until they are removed. `GET /v1/connections` gives each connection's `keys_from`.

## Making its place

`POST /v1/connections/{name}/make`, a person's alone, does what the connector does once signed in, as its manifest's `after_sign_in` says, with the sign-in the connection uses: the broker refreshes the tokens if they are running out and makes, for Google Drive, a folder named by its `folder_name`. The setting made is kept with the connection's settings, recorded as `connection.made`; one it has already is not made again. Google Drive's manifest gains `parent`, the folder the made folder is put in, `root` by default, so a team's folder can be made inside a project's own folder.

## Not in this

Using the keys of a connection of another connector; a chain of connections; one connection's keys shared between projects; moving a connection's keys to another.

## Exit criteria

1. A second Drive connection using the first's keys has its folder made inside the first's, with the first's tokens and without signing in again; its calls list its own folder with those tokens; its keys cannot be removed through it; removing it leaves the first's sign-in (test `a_folder_signed_in_with_another`).
