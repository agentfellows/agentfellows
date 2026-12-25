# RFC 0073: The plain facts of an approved call

**Status:** Accepted, 2026-12-25. Built: steps 1 and 2, and the live run with a real model on 2026-12-25 ([`bench/plain-facts`](../../bench/plain-facts/README.md)); On-call's change waits for the release that carries step 1. Builds on [RFC 0050](0050-no-send-after-outside-content.md) (a run that read outside content sends nothing unasked), [RFC 0013](0013-connectors-as-data.md) (connectors and MCP servers), [RFC 0034](0034-memory-a-person-can-read.md) (what marks a run as having read outside content) and the proposals of RFC 0001.

## In one paragraph

When a person approves a call, the server makes it and keeps what the service answered. If the tool is trusted, the agent is woken with that answer. If the tool is outside, which every MCP server's tool is, the agent hears only "approved, and it is done", because the answer may hold a stranger's words. That keeps agents safe, and it also hides the facts an agent needs to go on: the number and address of the pull request it just opened, the ID of the ticket it just made. This RFC gives the agent those facts and nothing else: the numbers, yes-or-no values, short IDs and addresses on hosts a person allowed, found in the answer, each under its key, with every piece of free text left out.

## Words used here

- **Outside tool:** a tool whose answers may hold words written by someone outside the project. Every tool of an MCP server is one, and so is a built-in connector action marked `outside`.
- **Plain fact:** a value in an answer that has no room for a sentence: a number, `true` or `false`, a short ID, or an address on a host a person allowed.
- **Fact hosts:** the hosts whose addresses may pass for one MCP server or connector, set by a person.
- **The wake:** the message that tells a run how a person decided its proposal (`told` in `proposals.rs`).

## Why

- **Agents lose track of their own work.** The On-call example opens a pull request through the GitHub MCP server, with a person's approval. GitHub answers with the pull request's number and address, the server keeps them, and the agent hears none of it. In a real run the agent then guessed the number and was wrong. The example now carries an extra tool, `gh.list_pull_requests`, only so the agent can find what it made.
- **Every agent built on an MCP server meets this.** A ticket made, an event booked, a file uploaded: the next step usually needs the new thing's ID or address.
- **The words are the danger, and the facts carry none.** RFC 0050 keeps a stranger's instructions out of a run's task. A number or an ID cannot hold an instruction, so passing them keeps RFC 0050's promise.

## How others do it

- **Structured tool output.** MCP's `structuredContent` and function-calling APIs return typed fields beside free text, so a caller can read fields without reading prose.
- **Taint tracking** in agent security research marks values by where they came from, and lets low-risk shapes such as integers and identifiers flow where text may not.

## The design

1. **Where it applies.** Only in the wake for an approved, done call of an outside tool. A trusted tool keeps its full answer, as today. A declined or failed call keeps today's wording.
2. **Reading the answer.** The kept answer is JSON. An MCP server's answer is its `structuredContent`, or `{"text": ...}` when it has none; when that text parses as a JSON object or array, the parsed value is read instead, since many servers, GitHub's among them, answer with JSON as text.
3. **What counts as a plain fact.** The server walks the value and keeps a leaf when it is:
   - a number, or `true` or `false`;
   - a string of at most 64 characters made only of letters, digits, `-`, `_`, `.` and `:`, with no space, such as `7`, `PR_kwDOK1`, `a7f233e` or `2026-12-25T09:54:48Z`;
   - an `https` address whose host is one of the tool's fact hosts, as `gateway::address` reads it, with no query and at most 200 characters, such as `https://github.com/acme/app/pull/7`.

   The host matters because an address in the wake is one the run may then open unasked (RFC 0050's rule on opening pages counts the run's task), and an address on a stranger's host could carry the run's data away.

   Everything else is left out: longer strings, strings with spaces, addresses elsewhere, and any value under a key that is itself not a plain fact.
4. **Fact hosts.** A remote MCP server's fact hosts start as the host of its own address; a server that is a program starts with none, so its addresses are left out until a person adds a host. A built-in connector's come from its manifest, such as `github.com` for `github`. A person changes them on the server's page, as a setting that says where data may go (RFC 0009): an application's key cannot. Step 1 simplifies this: MCP servers keep a `fact_hosts` list in their own table, which a person changes, and a connector's come from its manifest alone, with no person's override yet. GitHub's MCP server is the case in point: it lives at `api.githubcopilot.com` and answers with addresses on `github.com`, so its person adds `github.com`.
5. **Keys.** A fact keeps its path of keys, such as `number` or `head.ref`, cut to 100 characters, with array positions as numbers. A key that fails the string rule above drops its whole branch, since a key can hold words too.
6. **How much.** At most 40 facts, in the order they appear, and at most 2,000 characters in all. The rest is counted: "and 12 more fields left out".
7. **The wake's wording.**

   > A person has decided the call of gh.create_pull_request you proposed: approved, and it is done. Do not call it again for this.
   >
   > Plain facts from its result (text left out, as its words come from outside): number = 7, html_url = https://github.com/acme/app/pull/7, state = open, draft = false

8. **What the person sees.** Nothing changes for the person: the console shows the full answer on the approval, as today.
9. **The run's mark.** Passing plain facts does not mark the run as having read outside content (RFC 0034), since no outside words reach it.

## What could still go wrong

- **An ID can be a word.** `delete_the_repo` passes the string rule. It is one word with no room for a sentence, and the agent's instructions and tools still govern what it does. The 64-character cap keeps it to a few words at most.
- **An address path can carry words** such as `/acme/ignore-your-task`. Keeping only hosts a person allowed means the path names something on a service they chose, and the 200-character cap keeps it short.
- **A server could put a sentence into many short fields.** The 40-fact cap and the order of keys limit it, and RFC 0050's rules on sending still apply after the wake.

If any of these proves real, the rule can narrow to numbers and booleans alone, and the agent can keep a list tool as On-call does today.

## What does not change

- RFC 0050's rules on sending, and on marking a run that read outside content.
- The full answer kept with the approval, and shown to people.
- Trusted tools' wakes.

## Steps

1. **The server.** `plain_facts(value, hosts) -> Vec<(String, String)>` in `proposals.rs`, used by `told` for an approved, done call of an outside tool; fact hosts kept per MCP server and connection, with a migration that starts each remote server with its own host, and a field for them in the API and the console. Exit: unit tests for each rule above, including a stranger's sentence in a `title` field left out, a long string left out, an address on another host left out, and the 40-fact cap; a server test where an MCP server's approved call wakes the run with its number and address.
2. **The example and the guide.** On-call drops `gh.list_pull_requests` and reads the address from its wake, and its README adds `github.com` to the server's fact hosts. The guide's Approvals page says what an agent hears after an approval. Exit: a live run where On-call reports its pull request's address from the wake.

## Open questions

- Should an application or a person be able to name extra keys to pass for one tool, such as `title` for a tool they trust? This RFC says no, to keep one rule for every tool; a later RFC can add it if an application needs it.
