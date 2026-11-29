# RFC 0057: Actions that reach people

**Status:** Accepted and built, 2026-11-29. Builds on [RFC 0013](0013-connectors-as-data.md) (connectors as data, each action read, write or destructive) and [RFC 0050](0050-no-send-after-outside-content.md) (no send after outside content).

## Summary

A connector's action may say it is `public`: what it does reaches people outside the project, as a post, an email or a comment on a public page does, and cannot be taken back once they have seen it. The catalog marks Bluesky's post, Gmail's send, and GitHub's open issue, comment and edit comment. The mark is read from the manifest and shown in `GET /v1/connectors` and in each connection's actions in `GET /v1/connections`.

## Why

An application asking a person to approve an action wants to say how much rides on the yes. The level of RFC 0013 says whether an action reads, writes or destroys, but a write to a project's own Drive folder and a post seen by thousands are both writes. The first can be changed back; the second cannot. Only the manifest's author knows which an action is, so the manifest says it.

## Design

- **The manifest:** `public = true` on an action, false when not given. Only an action that writes or destroys may be public; a test checks the catalog.
- **The server:** the connector's `Action.public`, sent with each action in the two listings. Nothing else reads it: approving, refusing and the rule of RFC 0050 are unchanged.
- **The client and the SDK:** `public` on `ConnectorAction` and `ConnectionAction`, false when an older server leaves it out.

## Not in this RFC

Telling an MCP server's tool that reaches people from one that does not. MCP's annotations have no such hint, so an application treats an MCP tool that writes as it treats any other write.
