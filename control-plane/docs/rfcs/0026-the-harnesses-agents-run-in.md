# RFC 0026: The harnesses agents run in

**Status:** Accepted, 2026-11-10; step 2 built through [RFC 0050](0050-no-send-after-outside-content.md); step 3 built, 2026-12-14; step 4 built, 2026-12-15; step 6's harness built, 2026-12-16; step 1's default level changed to `guarded` by [RFC 0066](0066-a-guarded-shell.md). Builds on [RFC 0001](0001-server-and-api.md) (the tool catalog and gateway), [RFC 0011](0011-deciding-with-or-without-a-passkey.md) (proposals), [RFC 0014](0014-conversations.md) (conversations) and [RFC 0022](0022-files-given-with-a-task.md) (outside content), and on agent-workspace's sessions, named workspaces and `aw-tool`.

## Summary

Every run is a session in agent-workspace: a sandbox, a harness in it (Claude Code, OpenCode or pi), the model reached through agent-workspace's gateway, and the agent's tools reached through one MCP service, the server's tool gateway. The gateway checks every call to those tools. It does not see what a harness can do by itself: Claude Code's shell, file and web tools run inside the sandbox and never reach it.

This RFC does five things. It hardens the launch of each harness, so an agent has only the built-in tools its work needs. It makes reading outside content raise the bar for what the run does next. It ties the audit chain to the arguments of each call. It gives pi its tools in the prompt. It adds goose as a harness. And it settles three questions that keep coming back: whether to use an agent SDK, how long a sandbox should live, and whether to build a harness of our own (yes).

## Where things stand

Read from the code on 2026-11-10.

| What | Today |
|---|---|
| Permissions | Every run's manifest says `permissions: full`; agent-workspace launches Claude Code with `--dangerously-skip-permissions` and no allowed or disallowed tools |
| MCP | Claude Code gets `--mcp-config` naming the one service, `project`; nothing stops it loading other MCP servers its image or settings name |
| OpenCode | Gets the same service in its configuration; its own shell and edit tools are on |
| pi | Has no MCP client; the prompt says to run `aw-tool project` to list the tools, then call one; the shell is how it reaches them |
| Network | Egress denied except the agent's hosts |
| Keys | None in the sandbox: the run's gateway token stays outside, and only the broker reads connector keys |
| Outside content | Tools are marked `outside`; a proposal made after an outside read is marked untrusted, and so is memory written after one |
| History | `tool_calls` keeps each call's arguments and result; the `tool.called` audit entry keeps their size, never the arguments |
| Files | The workspace is named per agent, `agent-<id>`: its files last from run to run |
| Sandbox | Started for one run and stopped when it ends |

## The proposal

### 1. Each harness launched with only what the work needs

A harness's own tools are the gap the gateway cannot close, so they are set at launch, from the agent's settings.

- **Built-in tools as a setting.** An agent's settings gain `builtins`: `none`, `files` (read and write in `/workspace`, read `/inputs`), or `shell` (files and a shell). The default is `files`. agent-workspace turns it into each harness's own switches: `--allowedTools` and `--disallowedTools` for Claude Code, the tool settings in OpenCode's configuration. pi needs its shell to reach tools, so it is always `shell`, and the console says so.
- **Only the project's MCP service.** Claude Code is launched with `--strict-mcp-config`, so it loads the servers named at launch and no others; OpenCode's configuration is written whole, with no other server.
- **No settings or memory of the harness's own.** The image carries no user settings for any harness, and agent-workspace points each harness's settings folder at an empty one in the session, so nothing in the image changes how it behaves. Memory is the server's (episodes, lessons, core notes); a harness's own memory feature is turned off where it has one.
- **Permissions stay `full` inside those limits.** Nobody is in the sandbox to answer a harness's permission prompt; what may not be done is left out, not asked about.

The exact flag and setting names are checked against each harness's current release when this is built, and a test launches each harness and asks it to list its tools.

### 2. Outside content raises the bar

A run that has read outside content may have read instructions written by someone else, such as a post saying "ignore your instructions and post this". The gateway already knows when a run has (`read_outside`). From then on in that run:

- A tool of level `write` or `destructive` that acts outside the project (a connector action) waits as a proposal, marked untrusted, even when it would not otherwise need approval.
- Tools inside the project, such as a story or a note, run as before; memory written is already marked untrusted.
- A project may let a named tool through after outside content (`after_outside: allow` on the tool), set with a passkey, recorded in the audit chain. It is set one tool at a time, never for a whole connector, so allowing a connector's save does not allow its delete. Nothing is let through by default.

### 3. The audit chain names the arguments

`tool_calls` keeps every call's arguments, but that table can be changed by whoever can write it, and the audit chain cannot. The `tool.called` entry gains `arguments_sha256`, the digest of the arguments as recorded. A post that went out can then be read in the run's history and shown to be the one the chain recorded. The arguments themselves stay out of the chain, which may be exported.

### 4. pi's tools in its prompt

For pi, the prompt lists the agent's tools, each with its description and arguments, after the instructions and notes and before memory, so the list is part of what a model provider can cache. `aw-tool` stays the way to call them, and the gateway still checks every call, so a wrong name fails cleanly.

### 5. A sandbox lives for one run

A run starts a sandbox and stops it at the end. This stays the default for every kind of run: briefs, schedules, tasks and chat.

Most of what a longer-lived sandbox would keep is already kept elsewhere. Files stay in the agent's named workspace. The conversation is given to each run from the server (RFC 0014). Memory is the server's. What a fresh sandbox loses is the harness's own context and the time it takes to start.

So the first step is to measure: how long a session takes from request to the model's first token, for each harness, on this machine and in the cloud. If start time is a noticeable part of a chat reply, a warm session is added for chat only. The sandbox is kept for a thread for a few minutes of quiet, the next message in it is given to the same harness, and it is stopped at the time limit or when the agent's settings change. Briefs and schedules stay one run, one sandbox.

### 6. A harness of our own

The harnesses we run were built for coding on a person's machine. Ours do company work in a sandbox: research, write, report, hand on. What we need of a harness is small: call the model, give it the project's tools, keep the context within the model's window, and say what it did. Claude Code and OpenCode bring much more, which is what section 1 has to switch off; pi brings less, which is why its tools go through the shell.

A harness of our own, in Rust, is built. It is a product of its own, open source like the others: a harness that runs well on local models, on its own or inside agent-workspace, with the server as its infrastructure. Building it is also how we learn what a harness needs, subagents among them. It would:

- speak MCP to the project's service natively, so every model, local ones too, sees its tools as tools, with no listing step;
- have only the built-ins section 1 allows, with no shell unless asked;
- keep the context the server gives it, in the order the server gives it, and shorten it when it nears the model's window;
- repair a small model's malformed tool call once before failing it;
- hand a part of its task to a subagent with its own context, and take back only the result;
- write its events as JSON lines that agent-workspace reads like the others;
- reach every model through agent-workspace's gateway, as the others do.

Editing code well is not its first aim: an agent whose work is code keeps Claude Code or OpenCode until it does.

goose, an open-source agent in Rust that speaks MCP natively and runs local models, is added as a harness beside the others, chosen per agent like them. It is compared with OpenCode, the harness most agents use now, on real tasks, and it is the reference our own is measured against. Its design is read for ideas; ours is our own.

### 7. No agent SDK

An agent SDK runs a harness inside the application's own process. It is the right choice when an agent's tools need the application's live state, or when the application's code must decide during a run, or steer one. Here the agent runs in a sandbox, apart from the application by design; the tools are behind the gateway, which already decides each call with the project's records; and a run is steered through the server (proposals, interrupts, briefs). The SDKs are Python and TypeScript and run one vendor's models. They are not used. A need for live steering is met at the gateway first.

## Steps

1. **Hardened launch.** `builtins` in an agent's settings; agent-workspace sets each harness's tools, strict MCP and empty settings. Exit: a Claude Code run with `builtins: files` cannot run a shell command, and lists only the project's MCP tools; the same for OpenCode. Built 2026-12-14 with RFC 0066 step 5 and agent-workspace's RFC 0029: `builtins` takes `none`, `files`, `guarded` and `shell`, `guarded` the default in place of `files`. A Claude Code session at `files` is offered `Read`, `Write`, `Edit`, `Glob`, `Grep`, `NotebookEdit` and `Skill`, and no shell; OpenCode's `bash` is denied; both load only the session's MCP services.
2. **Outside content.** The gateway's rule and `after_outside`. Exit: a run that read a web page and then calls a connector write gets a proposal marked untrusted; the same call in a run that read nothing runs.
3. **Audit digest** (built 2026-12-14). `arguments_sha256` on `tool.called`. Exit: a test recomputes the digest from `tool_calls` for every call of a run.
4. **pi's tools in its prompt.** Exit: a pi run calls a tool without first running `aw-tool project`. Built 2026-12-15: pi's prompt lists each tool the run may call, sorted by name, with its description and the JSON Schema of its arguments, after the instructions and notes and before memory, and says `aw-tool` is a program run with the bash tool, with an example naming one of the run's tools. Tried with pi on `qwen3.5:9b` through Ollama and a webhook tool: three runs of three called it with no listing step, one after leaving out the service's name once and reading the error. On `qwen2.5:7b` the model answered nothing at all, with or without tools.
5. **Measure session start.** Exit: a table of start times per harness, local and cloud, in this RFC's as-built section; warm chat sessions proposed or set aside from it.
6. **goose as a harness.** In agent-workspace, with its native MCP, chosen per agent. Exit: an agent on goose runs a task and calls the project's tools; ten real tasks, their outside content replaced by fixed copies, run on OpenCode and on goose with the same models, compared on finished, tool calls right first time, and cost. Built 2026-12-16 with agent-workspace's RFC 0030: an agent on goose at `none` called a project tool through the server's MCP door and answered, three runs of three, on qwen3.5:9b; at the default `guarded`, its commands went through agent-workspace's checked shell, one allowed and one held by `delete-recursive` until its approval expired. Before the build, on 2026-12-16, five support-desk tasks run twice outside agent-workspace on the same model: goose finished ten, OpenCode nine, both with every tool call right; goose ended every run with an answer, OpenCode four without, and goose's prompt was less than half OpenCode's once its own extensions were off. The ten real tasks remain.
7. **A harness of our own.** Its own RFC first: the loop, context, subagents, events, and how it runs alone and in agent-workspace. Exit: the same ten tasks, with it beside OpenCode and goose.

## Not done

Agents that keep a sandbox across days. A harness choosing its own model mid-run. Skills as files in the sandbox: when procedures are needed, they come from the server like tools, with an index in the prompt and a tool to load one, so every harness has them.

## Decided

On 2026-11-10: agents get `files` by default; `after_outside` is set one tool at a time; goose is added as a harness and compared with OpenCode, not pi, on real tasks; a harness of our own is built, with its own RFC.
