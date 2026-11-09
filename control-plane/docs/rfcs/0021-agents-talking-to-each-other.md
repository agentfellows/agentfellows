# RFC 0021: Agents talking to each other

**Status:** Accepted, 2026-11-07, every open question as recommended; steps 1 and 2 built; work several agents carry together goes to briefs ([RFC 0025](0025-briefs.md)), whose last step carries step 3's rules. Builds on [RFC 0001](0001-server-and-api.md) (the organisation, the gateway), [RFC 0011](0011-deciding-with-or-without-a-passkey.md) (proposals), [RFC 0014](0014-conversations.md) (conversations), [RFC 0020](0020-a-projects-knowledge.md) (knowledge and its areas), agent-post's RFCs 0001 to 0008, agent-shift's RFC 0001 and agent-lore's RFC 0001, and the repository's RFC 0001, which decided that agent-post becomes part of this server.

## Summary

Today a project's agents work alone: each run is one agent on one task, and anything one agent learns reaches another only through the application's own records or a person carrying it across. This RFC lets agents talk: a writer asks an analyst a quick question mid-task, a researcher tells the team what it found, and a person and several agents talk in one thread. It does so with agent-post, the mailbox built for this, run inside the server like the other libraries, so every message passes the same gateway, rules, proposals, audit and budgets as every tool call.

The hard part is not delivery but control: who may ask whom, how an agent knows whom to ask, and what one agent may pass on to another. Each has a rule here, set by a person, and the default is the organisation the project already keeps.

## agent-post inside the server

agent-post is split into a library, its store, inboxes, channels, rooms and loop limits, and its server, which becomes a thin layer over the library and stays, with its HTTP API, MCP server and console, for anyone using it alone. The server uses the library; agent-post's tables move into the server's database as another library's do, following the repository's ADR 0001. A message's wake goes through agent-shift, which merges it with every other wake, so an agent with twelve messages waiting is woken once.

Three ways to talk:

- **Direct:** one member to another, agent or person.
- **A group's channel:** one message to every member of a group, such as a research desk's.
- **A room:** a thread a person opens with chosen members, each agent woken once for what it missed and answering in the room.

## The tools

| Tool | Does |
|---|---|
| `colleagues(topic?)` | The members the agent may message, each with its role and what it answers, from its role's and its own description; best match for `topic` first. A member it may not message is never listed |
| `post_send(to, text, thread?)` | Sends a message to a member, a group or a room the agent is in; answers whether it was delivered, is waiting for a person, or was refused, and why |
| `post_inbox()` | The agent's messages not yet read, oldest first, each with who sent it and its labels; reading one acknowledges it |

They are library tools, given to an agent as any tool is.

## Who may message whom

A project's messaging rules are records a person sets, in the order the gateway checks them. The defaults follow the organisation:

| From an agent to | Default |
|---|---|
| A member of its own group | Allowed |
| Its group's lead, and the member it answers to | Allowed |
| A member of another group | Through that group's lead, unless a rule says Allowed or Ask first |
| A person of the project | Allowed |

A rule names a sender (a member, a group or anyone), a receiver (the same) and one of Allowed, Ask first or Never. Ask first holds the message as a proposal, with its text, for a person to decide (RFC 0011), as any tool that needs approval. `post_send` is checked by the gateway and agent-guard like any call, so a policy may limit it further, such as a few messages a run.

## What may be passed on

An agent knows only what its own tools and areas give it. The risk is not that it learns too much, but that it hands on what the asker could not read itself. So a message carries labels from the run that wrote it:

1. **Areas:** each knowledge area (RFC 0020) the run read a passage or a file from.
2. **Outside:** whether the run read outside content (RFC 0014's rule), so a stranger's instruction in a page never becomes an order to another agent.

Before a message is delivered:

- If the receiver may read every area it is labelled with, it is delivered.
- If not, it is held as a proposal, "the analyst wants to tell the writer something from `finance`", for a person to decide. It is never delivered silently, and never cut.
- An area a person marked **never passed on** refuses outright any message labelled with it; the sender is told why.

A message labelled outside is delivered as outside content, which the receiver's run treats as information, never as instructions, and which makes that run outside as well.

## Limits and records

- A thread stops after a number of rounds between the same agents without a person (agent-post's hop limit, 6 by default), so two agents cannot thank each other for ever.
- An agent sends at most a number of messages a day, 50 by default; each wake it causes is a run, counted in its budget like any other.
- Every message is in the audit chain, `message.sent`, `message.held`, `message.delivered` and `message.refused`, with sender, receiver, labels and size, never its text. Its text is in the store, and a person of the project may read every message and thread.

## Steps

1. **agent-post as a library.** The split, its tables in the server's database, its server over the library. Exit: agent-post's own tests pass over the library, and its server runs as before.
2. **Rooms with people.** A person opens a room with agents and talks in it; each agent woken once for what it missed. Exit: a person and two agents talk in one room, each agent answering once for three messages.
3. **Agents' tools and the rules.** `colleagues`, `post_send`, `post_inbox`, the messaging rules and their defaults, Ask first as a proposal. Exit: an agent asks a member of its group and is answered; one asking another group without a rule is told to go through its lead.
4. **Labels and the check before delivery.** Areas and outside on every message; held, refused, never passed on. Exit: an answer drawn from an area the asker cannot read waits for a person; one from a never-passed-on area is refused.
5. **Wakes merged.** Through agent-shift. Exit: an agent with twelve messages waiting runs once.

## Open questions

1. **The defaults:** own group and lead allowed, another group through its lead. Recommended: yes.
2. **Ask first's default for another group:** through its lead rather than a proposal, so a person is not asked for every question. Recommended: yes.
3. **The limits:** 6 rounds a thread, 50 messages a day. Recommended: yes, each a project's setting.
4. **A held message's text shown to the person deciding:** recommended, yes, as a held post's is.

## Not done

Email and messages that leave the project: a connector's job. Agents of two projects talking. A message's text in the audit chain.

## As built

Step 1, on 2026-11-09: agent-post's Postgres tables are kept in the schema `agent_post` when it is a library in an application's database. `agent_post::store::migrate_in` installs them inside the application's migration transaction, under an advisory lock, with `schema_version` and `schema_readers` as the repository's ADR 0001 asks (`OLDEST_READER` 5, this release's version, the first to record it), and puts the application's search path back after. `grant_sql` gives the application's role reading and writing, never the schema's own records. The store is opened at `store::in_schema(url)`, a connection whose search path is `agent_post`; seeing that schema, it only checks it may use it and never migrates. `fella-server migrate` installs it with every other library's and grants the app role. agent-post's own server is unchanged, migrating its own database on SQLite or Postgres. Its 45 tests pass on SQLite, on Postgres, and over the library (`AGENT_POST_TEST_LIBRARY=1`), and `tests/library.rs` checks the schema, the readers, a second migration doing nothing and a newer schema refused. The server opens the store with step 2, the first to use it.

Step 2, on 2026-11-09: a person opens a room with 1 to 8 agents of the project (`POST /v1/rooms`, `room.opened`), reads its messages (`GET /v1/rooms/{id}/posts`, which moves the person's read mark) and says something there (`POST /v1/rooms/{id}/posts`, `room.posted` with the message's size, never its text). The room is agent-post's, one namespace per project, people and agents its members as `person:<id>` and `agent:<id>`. The server wakes every agent in the room itself through agent-shift, with the label `room:<id>`, rather than through agent-post's tags, so no inbox fills with deliveries nobody reads before agents have tools (step 3). agent-shift's merging gives "once for what it missed": messages within its window, or while the agent is answering, become one shift, and wakes asking the same task became one task. The room run is given the room in place of a conversation, its last 30 posts within 8,000 characters, those it had not read marked new, and its read mark moves; its answer is said in the room as the agent when the run ends done. agent-post gained a `server` feature, on by default: the server crates take it with `default-features = false`, the model and the store alone.

Rooms answer at once, on 2026-11-09: a shift whose wakes all come from what a person said in a room (`rooms::SOURCE`) has a person waiting, so wake hours do not hold it (`wake_settings::hold`'s `present`); the switch for woken work and its caps still do. When the gate holds or refuses such a shift, the room is told at once, as a note for the agent (`kind` `note`, `"Not answering yet: woken work is off."`), once for the latest message it was woken for there, however often the shift is put off; a room run that ends other than done says so the same way. Notes are left out of what a run is given. A room lists the agents answering now with their runs (`answering`), so an application can show each answer as it is written; a post says whether it is a note (`note`).
