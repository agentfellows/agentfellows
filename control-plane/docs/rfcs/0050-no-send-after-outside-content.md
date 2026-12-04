# RFC 0050: A run that read outside content sends nothing unasked

**Status:** Proposed and built, 2026-11-25. Builds on [RFC 0034](0034-memory-a-person-can-read.md) (what a run read from outside marks its notes) and RFC 0002's connectors.

## Summary

Text a run reads from outside the project, a web page, a post, an email, may carry someone else's instructions. The server marked such a run, so its notes and its proposals said so, but nothing stopped it sending: a run could read a page and then post what the page told it to. A catalog tool now says whether it `sends`, and a run that read outside content may not call one.

## Design

- **`sends` on a tool.** The application sets it for its webhook tools. A connector tool, an MCP server's included, sends when its action can write or destroy, whatever the catalog row says. Library tools never send.
- **Refused in the run that read, unless a person decides it.** A call of a sending tool that would run without a person, by a run that has called a tool marked `outside` which answered, is refused on every call and recorded with the rule `no-send-after-outside`. The agent is told to answer with what it would send, for a run that sends it. This holds for every agent and every run, a lead's as well as a run given its own tools. A sending tool that needs approval waits as a proposal marked untrusted instead: the person's yes on the exact content is the check, and a separate sending run would be given the same text, so splitting adds nothing. Amended 2026-11-25, the same day, when an application's rule that a post links only a page read in the same run made the stricter form leave no way to post a link.
- **Through a person after.** A run whose earlier content was untrusted, notes from an outside read in its memory pack or a file given to it, may call a sending tool only as a proposal a person decides, marked untrusted.
- **Opening a page is sending too.** Added 2026-12-04. The address of a page can carry text out, so a run given outside content opens unasked only an address it was given: one in its task, or one a connector answered whole, such as a search result. Any other waits as a proposal, and the person sees the address; once approved, the agent opens it by asking again. A task counts only when no other agent may have written it (`runs.task_outside`, version 53).
- **Migration:** version 48 adds `tools.sends`, false for every tool already there; the application's role may update it.
