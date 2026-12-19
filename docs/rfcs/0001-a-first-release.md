# RFC 0001: A first release

- **Status:** Accepted, 2026-11-07: private for now, the SDK kept private too, every other question as recommended. Done: v0.1.0 released, private, on 2026-12-12. Going public is decided apart from this RFC, and publishing the SDKs is [RFC 0003](0003-publishing-the-sdks.md).
- **Date:** 2026-11-07

## Summary

AgentFellows is twelve products in one repository, and most of what each was designed to do is built. None has been released: every crate is at version 0.0.0 and the repository is private. This RFC says where each product stands, what is left of its own RFCs, what "ready to release" means beyond features, and the order to get there, so the work can be chosen and finished rather than added to.

It does not decide to go public. It makes AgentFellows ready to, and asks the maintainer whether a first release is public or kept private until later.

## Where each product stands

| Product | What it is | Built | Left of its own records |
|---|---|---|---|
| `fella-server`, `fella-broker` (control-plane) | The server and the only program that reads a key | RFCs 0001 to 0013, 0016 to 0019 | 0014 steps 2 and 3, summaries and core notes; 0015 step 2, a waiting approval as AG-UI's interrupt; 0020 steps 3 to 6, the store in Drive, conversations saved, search by meaning, PDFs and Word files |
| `fella` | Runs the parts in order, at login, and updates them with a way back | RFCs 0001 to 0003 | nothing recorded; a first-run command for a new install (below) |
| `@agentfellows/sdk` | The TypeScript client of `/v1`, with `examples/news-desk` | RFC 0003 | published to npm; a second example |
| agent-armory | Connectors as data: manifests, providers, the engine, the catalogue | control-plane RFCs 0013, 0019 | more connectors; a manifest written by someone else, as a test of the format |
| agent-fs | One set of file tools over any place, `fella-fs` the program | RFC 0001 step 1, a folder | step 2, S3 |
| agent-shift | Shifts: one per agent, waits, schedules, the record | RFCs 0001, 0002, M1 to M3 | M4, first use from outside, a comparison with the alternatives, 0.1.0 |
| agent-herald | Notices: outbox, rules, recipients, digest, quiet hours, the feed | RFC 0001 | a push channel, ADR 0004's ntfy |
| agent-lore | Memory: records, scopes, packs, promotion | RFC 0001 | a team's lead promoting, as well as a person |
| agent-coffer | Secrets: grants, stores, the Keychain and Google Secret Manager | built | its README for strangers |
| agent-guard | Guardrails: a policy over a run's calls | built | its README for strangers |
| agent-post | A mailbox for agents: inboxes, channels, rooms, loop limits, wakes, MCP, a console | RFCs 0001 to 0008, M1 to M6 | no application uses it (below) |
| `fella-apple-model` | Apple's on-device model, served to the agent service | built | runs only on a Mac with Apple Intelligence: said so |

agent-workspace, which runs each agent in a sandbox, is its own repository while it is Go, and is released with its own records.

## agent-post

agent-post is finished and unused. Every other product is a library inside `fella-server`, which runs it; agent-post is a server of its own, with its own database, and nothing starts it. No application needed it: agents hand work to each other through the application's own records, such as a task assigned and reported on, and a person talks to one agent at a time. What agent-post adds that nothing else does is agents and people talking in a group, and agents telling each other things between runs, without loops and without one run per message.

Three ways:

1. **Into `fella-server`,** as a library like the others, with one real use: a room per thread, where a person and several agents talk, each agent woken once for what it missed; and two library tools, `post_send` and `post_inbox`, for an agent to tell another something between runs, within agent-post's limits. Its server and console stay, for anyone using it alone.
2. **Released on its own,** outside the first release of the platform, as it was first designed.
3. **Parked** until an application needs it.

Recommended: 1, if applications want group threads; otherwise 2, so the work is not lost and it is not presented as part of a platform that does not run it.

**Decided on 2026-11-07: 1.** agent-post becomes a library inside the server, its own server kept over it for anyone using it alone. How agents talk under control, who may ask whom, how an agent knows whom to ask and what one may pass on, is control-plane RFC 0021.

## What ready means

A feature list does not make a release. A stranger must be able to install it, trust it and build on it:

1. **An install that needs no other application.** `fella init` makes a new project on this machine: the database, the server's and the broker's settings, a key, and a person's first passkey; `fella up` runs it. A quickstart takes a stranger from nothing to one agent answering one task, through the SDK.
2. **A stable `/v1`.** `openapi.json` is the contract: from the first release, a change only adds, and anything taken away is marked deprecated for a release first. Errors keep their codes.
3. **Versions.** Each product its own semantic version from 0.1.0, as its README says, with a changelog; a release of the platform is a tag naming the versions it carries. Schemas already follow ADR 0001.
4. **A release that builds itself.** A tag builds `fella`, `fella-server`, `fella-broker` and `fella-fs` for macOS on Apple silicon and Linux on x86-64 and arm64, with checksums, and attaches the SDK's package file; it is published to npm only once the repository is public. Every product's CI passes, with its own test database started by CI, as agent-coffer's and agent-herald's need.
5. **Security.** `SECURITY.md` with how to report; a written threat model of the broker, the gateway, grants, proposals and program sandboxes; a review of each against it before the first tag.
6. **Words for strangers.** Each product's README says what it is, how to use it alone, and what it does not do; a docs site from them; Apache 2.0 throughout, with a `NOTICE`.
7. **Nothing private.** The names check already refuses a tracked file that names a private project; the history is checked once, before the repository is made public.

## In the first release, and after

**In,** because a platform without them is missing what agents need:

- Conversations that outgrow their budget, summarised (control-plane RFC 0014 step 2), and an agent's core notes (step 3).
- A waiting approval as AG-UI's interrupt (RFC 0015 step 2), so any client can ask a person in the run's own stream.
- The knowledge store in Google Drive, and ended conversations saved to it (RFC 0020 steps 3 and 4).
- Agents talking to each other through agent-post inside the server (control-plane RFC 0021).
- agent-shift's M4 and 0.1.0.
- The install and the quickstart.

**After,** each with its own RFC when it starts: search by meaning, PDFs and Word files, S3, a push channel for notices, a Python SDK, the microVM sandbox, hosted projects, placeholder secrets, bringing your own cloud and harness.

## Steps

Each step is done when its exit criterion is met.

1. **Decide the open questions below.** Exit: this RFC accepted.
2. **The features in.** Exit: each of the list above built to its own RFC's exit criterion.
3. **The install.** `fella init`, the quickstart. Exit: on a Mac that has never run it, a stranger following only the quickstart gets one agent's answer.
4. **Versions, CI, the release workflow.** Exit: a test tag builds every program for the three targets and every product's CI is green.
5. **Security and words.** Exit: the threat model written and every finding fixed or recorded; every README read as a stranger would.
6. **The first release.** Exit: tag `v0.1.0`, private or public by question 1.

## Open questions

1. **Public or private?** Decided: private for now, with tags to install from; public when the maintainer says.
2. **agent-post:** decided, 1, into the server (control-plane RFC 0021).
3. **The features in the first release:** decided, the list above.
4. **Linux in the first release,** the server and broker with Docker sandboxes: decided, yes.
5. **The SDK:** decided, kept private to test: a package file (`pnpm pack`) attached to the private release and installed from it; on npm only when the repository goes public.
6. **Versions:** decided, one per product, and a platform release naming them.
