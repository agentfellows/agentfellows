# RFC 0076: Deleting an agent

**Status:** Accepted, 2026-12-31; built. Builds on [RFC 0049](0049-a-retired-member-reinstated.md) (a retired member reinstated), [RFC 0034](0034-memory-a-person-can-read.md) (an agent's notes are files) and [RFC 0060](0060-a-console-in-the-server.md) (the console).

## In one paragraph

A person who tries the system makes agents they do not want to keep. They can pause one, and an application can retire one, but nothing removes one, and the console offers only the pause. This RFC adds two things. The console gets **Retire**: the agent's work stops, its history stays, and it can be brought back. And a retired agent can be **deleted forever**: an admin gives its name, and its settings, memory, files, conversations and everything its runs were asked and answered are erased. Two things stay on purpose: the audit chain, which nothing may change, and the money the agent spent, which budgets and insights go on counting.

## Why two steps

Retiring is safe, and it is what most people want. Deleting is not safe, so it is offered only once the agent is retired. By then its work has stopped, and a person has already decided once that the agent is not needed.

## Who may delete, and when

`DELETE /v1/members/{id}?name=...` answers 204. It takes:

- **A signed-in admin,** whose passkey session signed in within the last ten minutes. An API key is refused, whatever its scopes, so a leaked key cannot erase history.
- **An agent.** A person is removed on the People page.
- **The agent's name,** exactly, so nobody deletes the wrong one.
- **A retired agent with nothing going:** no run of it or of one it started, no approved call still being made, and no sandboxed run that ended in the last minute, whose last words may still be on their way.

Each refusal says what to do next.

## What goes and what stays

**Erased:** settings and their revisions, memory records, core notes, conversation summaries, the agent's own folder with its earlier copies, uploads, canvases and their answers, approvals, escalations, schedules, timers and waits, its warm sandboxes, its shares of files and knowledge areas, its own budget, and answers kept for repeated requests. In its runs, the task, prompt, answer, reason and most labels are blanked, and so are the arguments and results of its tool calls.

**Kept, so that totals stay true:** a row for each run with its cost, times and outcome, the ledger's entries, the fact that each tool call was made, and the labels that say where the money counts (a label budget's, `woken` and a brief's). The member's row stays without its name, marked deleted, to hang these on. It is in no list and no request finds it.

**Kept, because it is not the agent's alone:** the project's shared files, memory shared with a group or the project, messages in rooms, briefs, and other agents' runs.

**Kept, because it cannot be changed:** the audit chain. Each entry's hash covers the one before, so taking one out would break the proof for all that follow. The entries include every version of the agent's settings, instructions too, and the deletion itself as `member.deleted`. The guide says so plainly.

**Out of reach:** notifications already sent, the sandbox host's own record of a session, files in a place the project no longer uses, and backups.

## How it is done

The agent's files are in a folder or a bucket that only the broker reaches, so they cannot be part of a database transaction. They go first, by a call to the broker that removes nothing but `Agents/<one name>` and its earlier copies. The agent then leaves its rooms. The rest, memory and scheduled work included, is one transaction. If a step fails, the agent is still retired and still listed, and deleting it again finishes the work.

Each product removes its own: agent-fs has `Backend::remove`, which no agent's tool can call, agent-lore has `forget_all` for a scope, and agent-shift has `forget_agent`, which refuses while work of the agent is under way.

## Alternatives

- **Delete every row.** Budgets and insights would forget money that was spent, and a limit already reached would open again.
- **Encrypt each agent's audit entries and throw away the key.** This would make the audit log's words unreadable too. It needs a new encoding version and a place for the keys. It can come later, for entries written from then on, if someone needs it.
- **Delete after a waiting time.** Retiring is already that waiting time, for as long as a person wants.
