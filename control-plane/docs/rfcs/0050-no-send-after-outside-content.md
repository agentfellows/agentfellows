# RFC 0050: A run that read outside content sends nothing

**Status:** Proposed and built, 2026-11-25. Builds on [RFC 0034](0034-memory-a-person-can-read.md) (what a run read from outside marks its notes) and RFC 0002's connectors.

## Summary

Text a run reads from outside the project, a web page, a post, an email, may carry someone else's instructions. The server marked such a run, so its notes and its proposals said so, but nothing stopped it sending: a run could read a page and then post what the page told it to. A catalog tool now says whether it `sends`, and a run that read outside content may not call one.

## Design

- **`sends` on a tool.** The application sets it for its webhook tools. A connector tool, an MCP server's included, sends when its action can write or destroy, whatever the catalog row says. Library tools never send.
- **Refused in the run that read.** A call of a sending tool, by a run that has called a tool marked `outside` which answered, is refused on every call and recorded with the rule `no-send-after-outside`. The agent is told to answer with what it would send, for a run that sends it. This holds for every agent and every run, a lead's as well as a run given its own tools.
- **Through a person after.** A run whose earlier content was untrusted, notes from an outside read in its memory pack or a file given to it, may call a sending tool only as a proposal a person decides, marked untrusted.
- **Migration:** version 48 adds `tools.sends`, false for every tool already there; the application's role may update it.
