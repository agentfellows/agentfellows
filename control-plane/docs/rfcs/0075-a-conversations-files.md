# RFC 0075: A conversation's files

**Status:** Accepted, 2026-12-31. Nothing is built yet. Builds on [RFC 0014](0014-conversations.md) (conversations), [RFC 0035](0035-every-run-admitted.md) (every run admitted on its lane), [RFC 0050](0050-no-send-after-outside-content.md) (no send after outside content), [RFC 0062](0062-sandboxes-on-demand.md) (sandbox hosts) and [RFC 0069](0069-warm-sessions.md) (warm sessions), and on agent-workspace's RFC 0009 (persistent workspaces).

## Summary

An agent that works with files keeps them for the whole conversation, not only while its sandbox is warm. When the sandbox ends, the conversation's `/workspace` folder is kept. The conversation's next run, an hour or a day later, starts in a new sandbox with the same files in it. They are deleted after a number of quiet days, or when a person or the application says so.

## Problem

A person asks a research agent to collect prices into a spreadsheet. After lunch they write: "now add a chart". The sandbox ended after 5 quiet minutes, and the spreadsheet with it. The conversation still says that the file was made, so the agent looks for it, does not find it, and makes it again, at the person's cost and perhaps with other numbers.

This is the same for any agent that works with files: reports, data, documents or code.

## What exists today

- **Every run has a fresh `/workspace`** (RFC 0035). Before that, one folder was shared by all of an agent's runs, and it was given up because runs on different lanes could undo each other's work.
- **A warm sandbox** (RFC 0069) keeps the files between the runs of one conversation, for 5 quiet minutes by default, 30 at most, and 60 minutes in all.
- **A project's files** (RFC 0023) last, but the agent must be given a folder and must choose to save there. Its working files are not there unless it did.
- **agent-workspace can keep a named folder** (its RFC 0009), held by one session at a time. The server does not use it now. agent-workspace has no call to delete one, and no limit on its size.

## The design

### 1. What is kept

`/workspace`, for each conversation: one agent and one `thread:` label. Two conversations never share files, nor do two agents.

What is outside `/workspace` is not kept: installed system packages, running programs, and the harness's own state. Inputs and skills are fetched again for each run, as now.

`talk` agents have no sandbox, so nothing changes for them. Runs with no `thread:` label start empty, as now.

### 2. The setting

`keep_files` on an agent: the quiet days a conversation's files are kept after its last run, from 0 to 90. `0` keeps none. The default is 7.

`warm` stays as it is. A warm sandbox saves the start-up time; `keep_files` saves the files. An agent can have either or both.

### 3. How a run gets them

The server gives the conversation a workspace name made from an id of its own, never from the label's text, and puts it in the run's manifest. agent-workspace then mounts that folder at `/workspace`.

- **One run at a time.** agent-workspace lets one session hold a folder. A run whose conversation's folder is held waits for it in the queue. An idle warm sandbox that holds it gives way, as RFC 0069 already has it.
- **A run that fails or is stopped** leaves the files as they were at that moment, as a person's own folder would be.
- **Files that cannot be reached** do not stop the run. It starts empty, and its prompt says that the earlier files are not there, so the agent does not search for them.

### 4. Safety

- **Outside content is remembered with the files.** If any run in the conversation read outside content, later runs that get its files are treated as having read it from their start (RFC 0050). A text file saved from a web page is still a web page's text a day later.
- **Keys are not part of it.** Each run's tokens are its own and end with it, and no provider's key is in a sandbox. A secret that the agent itself writes into a file is kept with the file, as a warm sandbox does today.
- **The kill switch** ends the runs. It does not delete files.

### 5. Limits and deleting

- **Size:** 1 GB for a conversation and 10 GB for a project by default, both changeable. A conversation over its limit after a run is not kept, and the run's page says so. When the project is over its limit, the files unused the longest are deleted first.
- **Time:** deleted when the quiet days run out.
- **By request:** `GET /v1/conversation-files` lists them with their agent, thread, size and last use. `DELETE /v1/conversation-files/{id}` deletes one. The console shows the same list with a Delete button.
- **With the agent:** retiring an agent deletes its conversations' files.

Each deletion is in the audit trail with its reason.

### 6. More than one machine

A named folder is on the machine that ran the sandbox. That is enough when there is one sandbox host, which is how `fella init` sets a system up. With several hosts, or hosts that are created and deleted on demand (RFC 0062), the next run may be somewhere else.

So it is built in two parts. First, folders on one host, with a run sent to the host that has its files. Then saving them off the host: when a session ends, agent-workspace sends the folder to the server as one archive, and the next session fetches it as it fetches inputs. The server keeps it in the project's bucket (RFC 0072). Until the second part is built, a host that is deleted takes its conversations' files with it, and section 3's rule applies.

## Other ways considered

- **Keep the sandbox running for longer.** Simple, but each one holds memory and a place all day, for a person who may not come back.
- **Snapshot the whole sandbox.** Keeps installed packages too. Each kind of sandbox does this in its own way or not at all, and a snapshot is far larger than the files.
- **Tell agents to save into the project's files.** Works today for a finished report, and stays the right place for it. It depends on the agent remembering, and fills shared folders with half-done work.
- **One folder for each agent.** This was the design before RFC 0035, given up for the reason above.

## Not in this RFC

- Continuing the harness's own conversation (RFC 0069, Decided, 1).
- Files shared between conversations: that is the project's files.
- Prepared copies of a code repository. That helps coding alone, and AgentFellows is for any agent.

## Steps

1. **agent-workspace:** a call to delete a named workspace, its size in the list, and a clear answer when one is held.
2. **The server, one host:** `keep_files`, the name in the manifest, the match to a host, outside content carried over, the limits, the API and the audit events. The judge of shell commands is told today that `/workspace` always lasts from run to run, which has not been true since RFC 0035; it is told what is true for the run.
3. **The console, the SDKs and the guide.**
4. **Off the host:** the archive, kept in the project's bucket.

## Exit criteria

- A file made in a conversation is there for its next run after the first sandbox has ended, and after the system was restarted.
- Another conversation, another agent, and an agent with `keep_files: 0` do not see it.
- A run that gets files from a conversation that read outside content sends nothing unasked.
- Files are gone when their days run out, when they are deleted, and when the agent is retired.
- After step 4, the same holds when the host that made the file no longer exists.

## Decided

1. **On by default, 7 days.** People expect a conversation's files to be there. With 0 as the default, most people would meet the problem before they found the setting.
2. **The limits:** 1 GB a conversation, 10 GB a project.
3. **Step 4 waits.** Steps 1 to 3 are built now, and step 4 when someone runs several sandbox hosts.
