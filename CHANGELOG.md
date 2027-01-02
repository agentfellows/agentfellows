# Changelog

Every change worth knowing about to the server, its API, `fella` and the SDK, newest first. The format follows [Keep a Changelog](https://keepachangelog.com), and versions will follow [Semantic Versioning](https://semver.org): before 1.0, a minor version may change the API. [agent-shift](shift/CHANGELOG.md) keeps its own.

## Unreleased

### Changed

- **The image `sandbox-claude-code-base` is now `sandbox-base`.** It holds what an agent's image needs and no agent: Linux, Node, git, Python and `aw-tool`. Nothing in it is about Claude Code any more, so its name no longer reads as an image that ships Claude Code. If you turned on `FELLA_CLAUDE_CODE`, `sandbox.claudeCode` or `FELLA_HOST_CLAUDE_CODE`, you have nothing to do: the start pulls the new image and builds Claude Code's on it as before. If you built an image of your own on `sandbox-claude-code-base`, build it on `sandbox-base`. The recipe that adds Claude Code moved from the base into the `aw` image, and it is also in the repository, as `deploy/images/claude-code.Dockerfile` ([RFC 0005](docs/rfcs/0005-a-sandbox-base-for-every-agent.md)).

## 0.6.5

**Please update: earlier versions have a security gap.**

### Security

- **The model provider no longer acts for a sandboxed agent.** An agent could ask the provider to search the web, fetch a page, or call an MCP server at any address. Those requests did not pass the run's network rules, so data could leave a run that had no network, and most of their cost was not in its budget. They are now refused. Claude Code's own `WebSearch` therefore no longer works in a sandbox: give the agent the project's web search tool, which passes its rules and is recorded.

## 0.6.4

A first agent now takes a few clicks: setup lists the providers and their models, and the console fills in what you chose.

### Added

- **`fella init` lists model providers and their models,** to choose with the arrow keys or by typing part of a name: Anthropic, DeepSeek, Moonshot AI, MiniMax and OpenRouter, each shown with its address, or another provider at an address you give. Models are shown with their prices, and budgets count what they cost.
- **The console's Overview shows a new project its first steps:** make an agent, give it a task, see what it did and set a spending limit.
- **A provider profile has `models`,** the ones to offer an agent. `fella-server init` fills them from `FELLA_MODELS`, and names the profile from `FELLA_PROVIDER`.
- **Retire an agent, or delete it for good, from the console.** An agent's page has **Retire** next to **Pause**: its work stops and its history stays. Retired agents leave the main list for a **Retired** one, and each can be brought back or, by an admin who types its name, deleted forever. Deleting erases its settings, memory, own files and conversations; what it spent still counts, and the audit log keeps its entries. In the API it is `DELETE /v1/members/{id}`, for an admin's session only (RFC 0076). The database gains schema version 74.

### Changed

- **A new agent in the console starts with the provider and model you chose at setup,** and you can change them in its settings. It starts on `talk`, which needs no sandbox, so a first agent works without Docker.
- **A new system's provider profile is named after your provider,** no longer `Local`. The examples use the project's first profile.

### Fixed

- **The agent's settings page says what is missing** when no provider or model is chosen, and a new agent's daily budget starts at $1. It started at $0, which was refused.

## 0.6.3

One command now takes a new person from the install to an open console, and your API key is never kept in a file.

### Added

- **`fella key` adds or changes your model provider's API key,** `--forget` removes it before you delete a system.

### Changed

- **Setup is one guided flow:** the installer goes on to `fella init`, which asks for a folder and your API key, tries the key with your provider, starts the system and opens the console in your browser. It also offers to put `fella` on your `PATH`. `fella init --no-start` only makes the system, as before, and without a terminal nothing is asked or started.
- **Your API key is never in a file:** it is in the Mac's Keychain or the desktop's keyring on Linux. Where there is neither, as on a server, set `AW_UPSTREAM_API_KEY` where you start `fella`. `fella key` moves the key of a system made before out of its file. In `fella.toml`, a process's `secrets` names the variables it is given this way.
- **`fella init` takes any provider with an Anthropic-compatible API:** for a key that is not Anthropic's, it asks for the provider's address and the model. It also says what the key is for and where it is kept.

## 0.6.2

A new system is set up with two answers: a folder and your API key.

### Changed

- **`fella init` asks for your API key,** from Anthropic or DeepSeek, and a new system uses it: there is nothing to download first. **A local model is now asked for by name:** `fella init --model qwen2.5:7b`. Before, a system used that model unless told otherwise. The guide shows how to change the model later.
- **`fella init`'s questions are easier to read,** and the steps of `fella up` are in colour.
- **The installer shows the download's size and progress,** and tries again when the connection drops.
- **`-c` can come before the command,** as in `fella -c my-desk down`.

### Fixed

- **`fella up` says when macOS keeps `fella` out of your Documents, Desktop or Downloads folder,** and where to allow it. Before, it waited for many minutes without a word.

## 0.6.1

A first start on a laptop now shows each step and says what went wrong, and a system can run without Docker.

### Changed

- **`fella init` makes the system in the folder you are in:** with no folder named, it asks where the system should go and offers `my-desk` there. The instructions no longer put it in your home folder.
- **`fella up` shows each step:** it checks Docker and the model first, then shows a line for each process as it comes up, with what it is doing while you wait. It ends with how to join the console. `fella up` also starts a failed system again, without `fella down` first.
- **A system can run without Docker:** when Docker is not there, `fella init` asks whether to run without it or with it. Without it, the database is a Postgres 18 on the computer, which Homebrew installs if you agree, with its data in the system's folder. `--local` asks for this directly. Coding agents need Docker for their sandboxes: without it their runs fail and say so, and they work once Docker is installed and the system is started again.
- **`-c` takes a system's folder** as well as its `fella.toml`.

### Fixed

- **`fella up` says when Docker is missing or not running,** and what to do. Before, the system was started anyway and `postgres` failed.
- **A failed start shows the end of the process's log,** and the commands it suggests work from any folder. `fella logs postgres`, as it was suggested, failed outside the system's folder; a command run in the wrong folder now names the systems it knows.
- **The first start waits for the database's download:** `fella up` gave up after two minutes.
- **A system comes back after a restart of the computer when Docker opens slowly** (new systems): Postgres and agent-workspace wait for Docker. They used to give up after 15 seconds.
- **A system can be deleted and made again with the same name** (new systems): each has a database volume of its own.
- **A run on `claude-code` says when Claude Code is not installed:** where nobody turned it on, the run failed with Docker's "pull access denied". Its reason now says that Claude Code is not installed there, and which setting installs it.

## 0.6.0

A server now starts with the three open-source coding harnesses ready, and installs Claude Code only when you ask for it. Fresh server installs work again with this release.

### Changed

- **No published image holds Claude Code any more, and a server installs it only when you ask.** Claude Code is Anthropic's own program and is not open source. The release publishes `sandbox-claude-code-base` in place of `sandbox-claude-code`, and a system starts with the `opencode`, `pi` and `goose` harnesses ready. To use the `claude-code` harness, set `FELLA_CLAUDE_CODE=on` in the Compose `.env`, `sandbox.claudeCode=true` in the Helm chart, or `FELLA_HOST_CLAUDE_CODE=on` for rented sandbox hosts. The start then installs one fixed version of Claude Code from npm, so that machine needs to reach `registry.npmjs.org`; one that can't still starts with the other harnesses ready, and says that Claude Code's image could not be made. You can also name an image of your own `agent-workspace/claude-code:latest`. **If you run agents on `claude-code`, turn the setting on when you update.** A laptop with `fella init` is unchanged. Earlier releases can no longer be installed fresh, because `sandbox-claude-code` is no longer published: a system that is already running keeps working. If your agents work for people outside your organization, Anthropic's [legal page](https://code.claude.com/docs/en/legal-and-compliance) says what it asks of you.

## 0.5.0

An agent can show a decision, a plan or a table on a canvas and wake up with the person's choice, the console shows every canvas and every question, and the console is now black, white and grey.

### Added

- **An agent can answer on a canvas** (control-plane RFC 0074): with `canvas` set to `on` in its settings, the agent is given a tool, `show`, and shows a decision with a recommendation, a plan in milestones, a table or a warning instead of long text. The server checks each call against the catalog and, when it is wrong, tells the agent what to fix once; a second failure in a row is kept as the agent's own words in plain text, so nobody sees a broken canvas. Each canvas is kept with its run, with the text form made that day, and a conversation's next run is told what its agent showed. A run's AG-UI events carry each as a `canvas` event, and `GET /v1/runs/{id}/canvases` and `GET /v1/runs/{id}/canvases/{n}` read them with `runs:read`. A run keeps at most 20 canvases and 1 MB of them, each call at most 256 KB, and a subagent is not given `show`. The setting is saved with the agent's revision, so a newer catalog never changes an agent already running. A database is migrated to schema version 71.
- **A person's choice on a canvas wakes the agent** (control-plane RFC 0074): `PUT /v1/runs/{id}/canvases/{n}/answers/{block}` takes what the canvas's `canvas-action` event carries, `{ choice, declined?, note? }`, and the agent is woken with its question and the option's title, once for the answer. It needs the new scope `runs:answer`, which a page's backend can hold alone, or a person's session; it is not an approval and releases nothing. The same answer again is a `200` with `already: true` and wakes no one; a different answer to an answered question is a `409` (`already_answered`, with the first answer); a canvas of a run a person stopped is a `409` (`stopped`); a choice the canvas did not offer is a `422` with the code of the check. A run still going is woken when it ends. Each answer is a `canvas_answer` event in the run's AG-UI events and `canvas.answered` in the audit chain, without the note's words. The TypeScript and Python SDKs and the Rust client have the call.
- **The console shows what a run showed on canvases, and sets `canvas`** (control-plane RFC 0074): a run's page draws each canvas read only, with the questions people answered and their notes, and says when a canvas still waits for an answer or came from a run that had read outside content. An agent's settings page has a switch for answers on a canvas. The drawing is agent-canvas's renderer, copied into the console at a pinned commit. The guide has a page, "Show answers on a canvas", and both SDKs' READMEs and tests cover the new calls.
- **Every question on a canvas can be looked back over, and canvases can be kept for fewer days** (control-plane RFC 0074): `GET /v1/questions` lists the questions across runs with their answers, who gave them and when, filtered by time, agent, state and outcome, paged, with three figures for the period; the console has a read-only Questions page beside Approvals. The project setting `canvas_days` (`GET` and `PUT /v1/canvases/settings`, the section `canvas` of the settings document) deletes canvases older than that many days once a day, with their questions and answers, and writes `canvas.pruned` to the audit log with counts and no words. A read of, or an answer to, a deleted canvas is `410` `gone`. Schema version 72.

### Changed

- **The console is black, white and grey, and opens in dark:** the tab's icon is black and white too, and the console no longer follows the device's setting. The switch at the foot of the menu picks light or dark, and the browser remembers it. Gold marks what waits for a person, and a state is a colored word.
- **`fella init` draws its mark in the terminal's own text color,** so it shows on dark and light terminals alike.
- **Every release package carries the licenses of the libraries inside it:** the archives, the images and the Homebrew install hold a `THIRD-PARTY-LICENSES` file beside our own `LICENSE` and `NOTICE`, so you can read what each of the roughly 280 libraries asks of you.

### Fixed

- **A woken agent keeps its first task in view:** after each approval, the agent is reminded of the task its work began with. Before, each reminder quoted the wake before it, so after a few approvals the first task was cut away. A database is migrated to schema version 70, which keeps that first task with each run that goes on from another.

## 0.4.5

An agent hears the plain facts of an approved call, such as the address of the pull request it opened, and an agent's commits no longer name Claude.

### Added

- **An agent hears the plain facts of an approved call:** when a person approves a call of an MCP server's tool, the agent is woken with the numbers, yes-or-no values, short IDs and addresses in the answer, such as a new pull request's number and address, and never its sentences, which a stranger may have written. Addresses pass only on a server's fact hosts, which start as the server's own host and which a person changes on its page in the console or with `PUT /v1/mcp-servers/{name}/fact-hosts`; the GitHub connector allows `github.com`. A database is migrated to schema version 69, and `GET /v1/mcp-servers` answers each server's `fact_hosts` (control-plane RFC 0073).

### Changed

- **Agents' commits are their own:** an agent on Claude Code no longer adds a trailer naming Claude as co-author to its commits, or a line naming Claude Code to its pull requests, whatever model it runs (agent-workspace at 6ae2dce).

## 0.4.4

A new system can make its first agent straight away.

### Changed

- **A new system starts with a provider profile:** `fella init` now gives the project the profile `Local`, for the model chosen there, when the system is first started. Before, a system had no profile until the quickstart's hello example made one, so `fella agents add` or **New agent** in the console first asked for one on the Models page. The hello example finds `Local` and uses it. A system made before this release keeps working as it is, and can add a profile on the Models page.

## 0.4.3

Make an agent from Claude Code or the console, a run that goes on after each approval, MCP servers and connections as cards, a new look for the console, and a clearer first run.

### Added

- **`fella agents add FILE`:** makes an agent from an agent file, its settings between `---` lines at the top (name, harness, model, tools, budget and more) and its instructions below. It checks every tool is in the catalog first, says which line has an unknown setting, and leaves an agent of the same name as it is unless `--update` gives it a new revision. The Claude Code plugin's `/agentfellows:new-agent` now uses it, so Claude runs one command and never handles the key.
- **New agent in the console:** the Agents page has a New agent button for a person who may change the organisation. It asks for a name, makes the agent, and opens its settings page for its instructions, model and tools. An application or a coding agent still makes agents through the API.
- **`/agentfellows:new-agent` in the Claude Code plugin:** makes one agent with its settings, from a description or an agent file (settings at the top, instructions below), through the API, and checks it. It asks a person to switch on any tool the catalog lacks, and never handles a key.
- **A plugin for Claude Code, `agentfellows`** (RFC 0004): a skill that knows how an app on AgentFellows is built, templates for a TypeScript or Python server and a React or plain page, type-checked against the SDKs in CI, and `/agentfellows:new-app`, which asks a few questions with options and then builds the app, runs it once and checks its page. Install it with `/plugin install agentfellows --marketplace agentfellows/agentfellows`. The guide's new page, [Build with a coding agent](docs/guide/src/coding-agents.md), shows how.
- **`fella invite NAME`:** invites a person to the console and prints the link they join with. It runs `fella-server invite` with the settings `fella up` gives the server, so the link uses the system's own address. Before, running `fella-server invite` by hand on a system `fella init` made printed a link on port 7080 even when the system ran on another port.

### Changed

- **A clearer first run:** Homebrew's message after installing points to the quickstart instead of giving example commands, `fella init` draws the current mark, and the quickstart starts the system with the same command `fella init` gives.
- **The console's Tools and Connections pages show cards.** Each MCP server is a card with its logo, opening a page of its own for its tools, with those on listed first and a box to find one. Adding an MCP server is a screen of its own, with a short guide to the three ways a server runs. Connections are cards with each service's logo, grouped as ready, not set up yet and used by the server, and adding a second account is a screen of its own.
- **The console's titles and dark mode:** page and panel titles and large figures are set in a serif, and dark mode is near black in place of grey.
- **The console's colors:** fewer, each with one job and muted: indigo for actions and where you are, lime only for what waits for a person, teal and indigo for charts, and the usual colors for a state (blue running, green done, red failed, amber a warning). The main button is indigo in place of lime. A failed or stopped run's state now shows in red, and a run stopped by its budget in amber. An agent is shown by its name, without an initial, and the name links to the agent's page wherever it appears.
- **The Overview's decisions chart** is a donut: the share approved, declined and expired over the days shown, each with its count beside it, in place of bars by day.
- **The guide's look** follows the console's: titles in a serif, dark mode near black, and links and buttons in the console's muted indigo. The Outfit font is no longer shipped with it.
- **`fella init`'s closing steps:** step 2 is now joining the console with `fella invite`, and the console's address is given as `localhost`, the address its passkeys belong to; a passkey made there does not work at `127.0.0.1`. For a provider's model, such as `claude-sonnet-5-5`, it points to the quickstart's API provider steps in place of `ollama pull`.
- **Quickstart:** a fifth step, opening the console.
- **`fella init`'s `fella.toml`** has `FELLA_PRIVATE_ADDRESSES` as a comment, ready to uncomment for an app on the same machine whose webhook tools the server must call, and its closing message points to Build with a coding agent.

### Fixed

- **A run started in the console goes on after each approval.** Each run the agent page starts is a conversation of its own, so when one of its calls waits for a person, deciding it wakes the agent to carry on. Before, the run ended at the first approval and nothing continued.
- **The console's Approvals page shows new requests by itself,** checking every few seconds while it is open, so the next step of a run woken by a decision appears without reloading. While a decision is made it says what is happening: waiting for the passkey, then making the approved call, which can take a few seconds with an outside service.
- **The console's charts:** the figure for the tallest bar now sits above the chart, so it no longer cuts into the bar when the tallest one is the last day's.
- **MCP tools' answers that carry a file:** the text of an embedded resource in a tool's answer now reaches the agent. GitHub's server answers `get_file_contents` with the file in a resource and a line about it in text, and only the line got through, so an agent could not read code.
- **An MCP server's name taken by a connection:** the error says which connection on the Connections page holds the name, such as the built-in GitHub connector for `github`, and offers another.
- **The console's Tools page:** a tool switched on says so under its switch, with how its calls are decided and a link to change that, and the catalog shows it at once. An MCP server's tool that does not say it deletes nothing is marked "may delete" in place of "deletes". The catalog names an MCP tool's server, such as "MCP: GitHub", in place of "Connection".
- **The console's Agents page** says the ways an agent is made, with a link to how, and shows an agent as running or idle in place of "active". An agent's settings say how many tools it has, and say plainly when it has none.

## 0.4.2

Python in every sandbox, the SDKs on npm and PyPI, and a guide link on the console's Command rules page.

### Added

- **Python in every sandbox:** each harness's sandbox image has `python3` (agent-workspace at 680e1c8), so an agent can run the Python scripts it writes. Before, an approved `python3 report.py` failed with "command not found", as a run of the guarded shell with a real model showed (control-plane `bench/guarded-shell`).

### Changed

- **The console's Command rules page links its guide,** Guard shell commands, and the console shows the latest AgentFellows mark.
- **The SDKs are on npm and PyPI** (RFC 0003), from 0.4.1: `npm install @agentfellows/sdk` and `pip install agentfellows`. A published release puts each new version there through `publish.yml`. The quickstart installs `fella` with `install.sh` and the SDKs from the registries; building from source is its last section.

### Fixed

- **A sandbox's plain-HTTP uploads are counted** at the bytes they really send: agent-workspace's edge read a request's size from its `Content-Length`, so a chunked upload was recorded as 0 bytes out.
- **`aw watch` shows a warm session between runs as idle,** with the time until it ends, in place of a bare ellipsis.

## 0.4.1

Fixes, a TypeScript SDK that runs when installed, `install.sh`, and `[[process]]` in `fella.toml`.

### Added

- **`install.sh`** installs `fella` and the programs it runs from a release, after checking the package's checksum: `curl -fsSL https://raw.githubusercontent.com/agentfellows/agentfellows/main/install.sh | sh`. `FELLA_BIN_DIR` says where (`~/.local/bin` by default) and `FELLA_VERSION` which release (the latest by default).

### Changed

- **`fella.toml` names each program it runs a process** (fella ADR 0006): `[[process]]` replaces `[[part]]`, `fella status` heads its column `PROCESS`, the status file lists `processes`, and `fella logs PROCESS` follows one. A file with `[[part]]` is refused with a message to rename it. Files written by `fella init` before 0.4.1 need each `[[part]]` renamed.

### Fixed

- **The TypeScript SDK runs when installed** (RFC 0003): its package holds JavaScript and declarations built from the source. The 0.4.0 file held TypeScript, which Node does not run from `node_modules`.
- **A service's sign-in tokens never print:** a connection's OAuth access and refresh tokens are left out when its record is formatted, as in a log.
- **An MCP program that pages its tools forever is cut off** after the same number of pages as a server at an address.
- **Drafting a connection from an OpenAPI address times out** after 60 seconds, and its size limit holds while it is read, not after.
- **Google Secret Manager lists every key:** a page token with `+`, `/` or `=` is sent encoded, so the next page is no longer refused.
- **A notice with a status the server does not know is refused** as a damaged record, not read as suppressed.
- **`fella update` says when backing out fails:** a failed resume or `down` while an update is undone is printed.
- **Messages say what is true:** an MCP server's address may be http or https; an imported run with an outcome renamed in 0.2.0 is refused with today's outcomes listed; the Bluesky limit speaks of the project; the web tool's User-Agent carries the server's version.

## 0.4.0

A project's files kept in a bucket, so a server in Docker, on Kubernetes or on a cloud machine keeps them: Cloudflare R2, AWS S3, Backblaze B2, MinIO or SeaweedFS.

### Added

- **`fella-fs` serves a bucket** (agent-fs RFC 0001 step 2): `fella-fs [--change] s3://bucket/prefix` gives the same file tools over a bucket of S3 or a store that speaks its API, such as R2, B2, MinIO or SeaweedFS, its key from `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`, with `AWS_REGION` and `FELLA_FS_S3_ENDPOINT`. A folder is a prefix; moving copies and then removes, at most 1,000 files a folder.
- **A project's files in a bucket** (RFC 0072): the built-in connection `bucket` (`endpoint`, `bucket`, `prefix`, `region`, each a person's; its keys `access_key_id` and `secret_access_key` kept by the broker; no actions) may be chosen with `PUT /v1/knowledge` as where the project's files are kept, on any machine. It is reached once when chosen, so a wrong key is refused at once. Shares, versions, uploads, moves, the index and the agents' file tools work over it as over a folder. The console's Files page chooses one under *Keep files in a bucket*, says where the files are kept, and moves them elsewhere; the guide's Files page describes both places. Tried live on Linux in Docker with Cloudflare R2.

### Changed

- **An MCP server's tools kept for its screens are left out** (RFC 0051): a tool whose MCP Apps `visibility` lacks `model` is not listed, for a server at an address or a program, so no agent can be given it. A tool already listed drops out when its server's tools are listed again.

## 0.3.0

Agents split their work and keep their sandboxes: subagents, helpers and warm sandboxes. Commands are guarded by default on Claude Code, OpenCode and goose. A project adds a service the catalogue lacks from its OpenAPI description, and MCP servers that take a key in a header. Schema versions 64 to 68: run `fella-server migrate` before starting the new server. The sandboxes need agent-workspace at 435fc64 or later, for warm sessions (its RFC 0032).

### Added

- **MCP servers signed in with a key** (RFC 0071): `POST /v1/mcp-servers` takes `sign_in`, `oauth` (the default) or `header`, and for `header` each header's whole value in `headers`, such as `X-API-Key` or `Authorization: Bearer ...`, at most 8. The broker keeps each value, sends it to that server alone and scrubs it from answers; agents never see it. The server's tools are listed at once and answered as `tools`, with `tools_error` when listing failed. A server that refuses a key is marked as stopped working; `PUT /v1/mcp-servers/{name}/secrets/{header}` gives a value again. The list answers `sign_in` and the header names. A plugin's server whose headers carry keys is added the same way. In the console, Add an MCP server asks how it signs in, and a server's panel gives its key again. Schema version 68.
- **Six services in the catalogue:** Slack, Asana, HubSpot, Intercom, Sentry and SendGrid, each with its recordings.
- **A project's own services** (RFC 0070): a service the catalogue lacks is saved as a project connector, a connector and its provider kept as versions, each checked as any connector, its recordings replayed. No agent uses a version until an admin approves it by its digest with a passkey session; then the project has a connection named as it. `GET` and `POST /v1/project-connectors`, `POST /v1/project-connectors/draft`, `GET`, `PUT` and `DELETE /v1/project-connectors/{name}`, `POST /v1/project-connectors/{name}/approve`. A draft takes an OpenAPI description or a service's domain, looked up in APIs.guru. `fella connectors add`, `update`, `list` and `show`. In the console, Connections › Add a service and the service's page with Approve. A service that signs in with OAuth 2 is refused at approval. A guide page, Your own services.
- **Drafting a connector** (RFC 0059): `fella connectors draft` writes a connector and its provider from an OpenAPI 3 description, a file, an `https://` address or a domain, with each action's level from its method and a list of what to check. `fella connectors stand-in` answers like the service from the same description, on this machine, to try a connector with no account.
- **Warm sandboxes** (RFC 0069): a run's sandbox is kept after it, for the next run of the same agent in the same conversation, which starts there with its own prompt, tokens, budget and time limit and finds the files the run before left. An agent's new setting `warm` gives the minutes of quiet (0 to 30, 5 by default, 0 for none); `warm_for` takes `conversations` (the default) and `trees`, a lead's runs on its lane. A run takes a warm sandbox only with the same settings revision, harness, model, profile, own tools and own skills, and records `warm_from`; its events, output and cost are its own. A run in a sandbox where an earlier run read outside content sends nothing unasked. A warm sandbox ends when its quiet or 60-minute life runs out, its agent's settings change, the kill switch is set, a run needs its room, the project's `max_warm` (4 by default) is passed, or a person ends it; `sandbox.kept`, `sandbox.reused` and `sandbox.ended` are in the audit chain. `GET /v1/warm-sandboxes`, `DELETE /v1/warm-sandboxes/{id}`, `GET` and `PUT /v1/warm-sandboxes/settings`, and the settings document's section `warm`. Schema version 66. Needs agent-workspace with its RFC 0032. In the console, an agent's settings set both under Warm sandbox, a run's page links the run whose sandbox it took, and the Runs page lists the warm sandboxes with End. A guide page, Warm sandboxes, under Execute.
- **Helpers** (RFC 0068): an agent hands a piece of its task to another agent of its project. An agent's new setting `about` says what it is for in one line, at most 200 characters; `helpers` names up to 8 agents with `about` set that it may hand work to, and needs `subagents: server`. `subagent_run` then takes `agent`, one of their names, and its description lists each with its line. The helper's run has the helper's own instructions, model, harness and tools, which `tools` and `skills` narrow, falls under the helper's limits and budgets, and counts toward the parent's `max_subagents` and tree cost. When the parent read outside content, a sending call of the helper's waits for a person. In the console, an agent's settings set both under Subagents, its page lists its helpers and the agents it helps, and a run's page names each subagent's agent. The guide's Subagents page tells how.
- **Subagents** (RFC 0067): an agent hands a piece of its task to a subagent with the tool `subagent_run`, given to every run of an agent whose new setting `subagents` is `server`. The subagent is a child run of the same agent, admitted under every limit its agent falls under and charged to the budgets; the call returns its answer, waiting up to 4½ minutes or the run's time left. A subagent a full limit holds back, or one still working when the wait ends, answers later by waking its parent's agent. `max_subagents` (1 to 10, 3 by default) bounds a run's subagents at once; a subagent starts none of its own. Its `tools` argument takes a tool's name or the name the harness shows the model, such as goose's `project__web_fetch_47131dd2`. `subagents` also takes `harness`, the harness's own subagent tool and the default on Claude Code, OpenCode and goose, and `off`, the default on any other harness; choose `server` to spread an agent's work over sandboxes; with `server` and `off` agent-workspace turns the harness's own off (its RFC 0031). A run has `subagent`. In the console, an agent's settings choose both under Subagents, and a run's page lists its subagents with their state and cost. A guide page, Subagents, under Execute.
- **goose as a harness** (RFC 0026 step 6): an agent's `harness` takes `goose`, which agent-workspace runs with goose's own MCP client (its RFC 0030), so the project's tools are tools of its own. With `builtins` absent it is `guarded`, like Claude Code and OpenCode. The sandbox images gain `sandbox-goose`.
- **pi is given its tools in its prompt** (RFC 0026 step 4): each tool the run may call, with its description and arguments, after the instructions and notes and before memory, so pi calls a tool with `aw-tool` without listing them first.
- **A judge's thinking off** (RFC 0066): the `judge` connection's setting `thinking`, `off` unless set to `on`. Off sends an `openai` judge `reasoning_effort: "none"`, and asks again without it if the judge refuses the field. Qwen3.5 9B through Ollama answers in 1.7 s a command, not about 12, with the same verdicts.
- **The bundled judge on Kubernetes** (RFC 0066): the Helm chart's `judge.enabled` runs `fella-judge` at the Service `<release>-judge`, port 8080, its model in a volume of its own kept on `helm uninstall`.
- **Commands in the console** (RFC 0066 step 7): Govern › Command rules shows the rules in order with the defaults marked, lets an admin change the project's own and choose its judge; an agent's settings choose what it may run; a run's page lists its commands with what decided each; a held command's approval shows its scripts in full. `GET /v1/policy/commands` and `GET /v1/runs/{id}/commands`; the judge's settings `{}` remove the judge.
- **Guarded commands on OpenCode** (RFC 0066 step 6): `builtins: "guarded"` now takes the harness `opencode` as well as `claude-code`. agent-workspace turns its own shell off and gives it a `shell` tool that asks the gateway before each command (agent-workspace's RFC 0028). pi stays `shell`.
- **The bundled command judge** (RFC 0066): the image `fella-judge`, llama.cpp's server with Qwen3.5 9B, its thinking off, fetched into `/models` the first time and loaded only if its SHA-256 is the one expected; the image holds no model. The compose file runs it with `--profile judge`, at `127.0.0.1:7272`, for a project's `judge` connection.
- **A guide page, Skills & plugins** (RFC 0064 step 7): the library and its versions, installing a plugin by plan and apply, trust, the scan and waiting MCP servers, from the console, the command line and the API. The commands page lists `fella skills` and `fella plugins`; the README and the features list name them.
- **The settings' skill picker** (RFC 0064 step 6) shows each skill's version and source, marks an untrusted plugin's, links each to its page, and keeps a skill the agent names that the library does not hold, which a save used to drop.
- **Plugins in the console** (RFC 0064 step 5): a Plugins tab beside the skill library, a plugin's page with its skills, MCP servers and a scan of its files, and for an admin installing from a Git repository or an archive, checking for an update, updating to another release, trusting and removing, each through a plan page that shows what changes, what the scan found and whether it will be trusted, and applies only that plan. A plugin's waiting MCP server is added on the Tools page, filled from the plugin.
- **Refusals by how things stand say so:** a save over a newer skill version, removing a skill an agent names, and a plugin plan refused for the skills it takes or brings answer `conflict: …` in place of `already exists: …`; the status and code are unchanged.
- **fella into a closed pipe:** `fella skills list | head -1` and the like no longer panic when the reader stops; fella ends quietly, as other programs do.
- **Changing skills in the console** (RFC 0064 step 4): an admin adds a skill, `SKILL.md` written on the page and other files chosen one by one or as a folder; changes a saved skill from its current version, a save over a newer one refused and linked; removes one no agent names, a refusal naming the agents; and moves a skill in `Skills/` of the project's files to the library as `files:Skills/<name>`, its files left in place. A plugin's skill changes only with its plugin.
- **The console's Skills page** (RFC 0064 step 3): Maintain › Skills lists the library, filtered by name and by plugin, with each skill's version, source, the untrusted plugins marked, and the agents that name it; and the skills in `Skills/` of the project's files the library does not hold. A skill's page draws its `SKILL.md`, opens its other files as text, lists its versions newest first and opens an earlier one. An agent's page links its skills.
- **`fella skills` and `fella plugins`** (RFC 0064 step 2): the skill library and plugins from the command line, through the server found in the system's `app.env`, or `FELLA_URL` and `FELLA_KEY`. `skills` lists, shows, adds a folder as a new version (refused over a newer one), removes and moves a skill from `Skills/` to the library. `plugins` adds from a Git repository at a tag or branch, or an archive, and lists, shows, updates, scans, trusts and removes; every change prints its plan and scan and asks first, and `--yes` applies only with the plan's `--fingerprint`. Every command answers `--json`. The Rust client reads a skill's `agents`.
- **Which agents use a skill:** `GET /v1/skills` and `GET /v1/skills/{name}` answer `agents`, each agent whose current settings name the skill, as `{id, name}` (RFC 0064).
- **A tool call's arguments named in the audit chain:** each `tool.called` entry carries `arguments_sha256`, the SHA-256 of the arguments as recorded, so a call in a run's history can be shown to be the one the chain recorded; the arguments stay out of the chain (RFC 0026).
- **Guarded commands** (RFC 0066): an agent's `builtins: "guarded"` has each command its `claude-code` harness runs decided first by the project's command rules and agent-guard's defaults, `run`, `refuse` or `wait`, and recorded as a call of `shell` with what it printed. agent-workspace's hooks ask the gateway's MCP door with `agent-workspace/check_command` and report with `agent-workspace/command_ran` (agent-workspace's RFC 0027). A command that waits is put to a person as an approval of `shell`, the people who may decide it told at once; the hook's answer is held until they decide, at most 10 minutes or the run's time left, and the command runs only if approved. A project may set a judge, its `judge` connection, for the commands a rule leaves to one, such as running a script: reached as a model (`openai` or `anthropic`) or as a judge API, through the broker with its key or a provider's; `safe` runs, anything else waits for a person, and each verdict is kept by the digest of the command and its scripts. Schema version 64 adds `judged`.
- **agent-guard decides command lines:** rules `allow_command`, `judge_command`, `wait_command` and `refuse_command`, `Policy::decide_command`, and default rules for a shell tool (agent-guard ADR 0004).

### Changed

- **Agents on Claude Code and OpenCode are guarded unless set otherwise** (RFC 0066 step 5): with no `builtins`, each command such an agent runs is decided first, by the project's command rules, its judge or a person. Before, it ran every command. This holds for agents that already exist and set nothing; to keep the old way, set `builtins: "shell"`. pi stays `shell`. `builtins` also takes `none`, the project's tools only, and `files`, files but no commands. Every session now loads only the project's MCP service and no settings of the harness's own. Needs an agent-workspace with its RFC 0029.
- **Applying a plugin's plan with a person's session** needs a sign-in from the last 10 minutes, as inviting a person does; an older one is refused with `sign_in_again`. A key applies as before (RFC 0064).

### Fixed

- **The console keeps `builtins`:** saving an agent's settings in the console set it back to `shell`; the form now has the setting.

## 0.2.0

The API takes the names other job and approval systems use, in one break with no aliases: read the table below before upgrading. Migrating the database renames what it already holds, so keys, runs and escalations carry on.

### Added

- `fella init` welcomes a person to a new system with three numbered next steps: start it, open the console, build an app from `app.env`. Piped, or with `NO_COLOR` set, it prints them as plain text.
- The guide's [Configuration](docs/guide/src/settings.md) page lists every `FELLA_` setting the programs read, by program, and a [glossary](docs/guide/src/glossary.md) explains the API's words.

### Fixed

- `too_many_requests` is listed among the API's error codes, so typed clients know the code a `429` answers with.

### Changed, breaking: common names in the API (control-plane RFC 0065)

Old names stop working in this release, with no grace period. Rename each one below.

| Before | Now |
|---|---|
| `places` on `PUT /v1/limits/{key}` and in each limit | `max_concurrent` |
| `FELLA_AGENT_PLACES` | `FELLA_AGENT_MAX_RUNS`. The server refuses to start while the old name is set |
| Run outcomes `error`, `stopped`, `refused`, `breaker`, `budget`, `lost`, `time` | `failed`, `cancelled`, `blocked`, `guardrail`, `budget_exceeded`, `interrupted`, `timed_out`. `done` stays. Runs already ended are renamed when the database is migrated |
| Audit kinds `run.error`, `run.stopped` and the rest, for new records | `run.failed`, `run.cancelled` and the rest. Records already in the chain keep theirs |
| Metric `fella_runs_refused_total` | `fella_runs_blocked_total` |
| Rust client `Outcome::Error`, `Stopped`, `Refused`, `Breaker`, `Budget`, `Lost`, `Time` | `Outcome::Failed`, `Cancelled`, `Blocked`, `Guardrail`, `BudgetExceeded`, `Interrupted`, `TimedOut` |
| `/v1/proposals`, `listProposals`, `getProposal`, `decideProposal` and the `Proposal` record | `/v1/approvals`, `listApprovals`, `getApproval`, `decideApproval` and `Approval`; a list answers `approvals` |
| The scope `proposals:read` | `approvals:read`. Keys that hold it are given the new name when the database is migrated |
| `proposal_id` in a tool's result, the webhook body and wake data; `proposed_by` | `approval_id`; `requested_by` |
| `propose: true` on `POST /v1/connections/{name}/calls`; a connection's `application_proposed` | `request_approval: true`; `application_needs_approval` |
| `proposal_hours` in the escalation limits; the escalation kind `proposal` | `approval_hours`; `approval`, renamed in open escalations and in the rules that choose a policy |
| AG-UI `CUSTOM` event `proposal`; audit kinds `proposal.made` and the rest, for new records | `approval`; `approval.made` and the rest. Records already in the chain keep theirs |
| Rust client `proposals`, `proposal`, `propose_connection`, `dry_run_proposal`, `Proposal`, `ProposalStatus` | `approvals`, `approval`, `request_connection_approval`, `dry_run_approval_request`, `Approval`, `ApprovalStatus` |
| `/v1/notices` and its operations (`listNotices`, `sendNotice`, `noticeFeed` and the rest); `NoticeItem`, `NoticeList`, `NoticeSettings`, `NewNotice` | `/v1/notifications`, `listNotifications`, `sendNotification`, `notificationFeed` and the rest; `Notification`, `NotificationList`, `NotificationSettings`, `NewNotification`; lists and feed messages answer `notifications` |
| The scope `notices:write` | `notifications:write`. Keys that hold it are given the new name when the database is migrated |
| Audit kinds `notice.sent`, `notice.acknowledged`, `notices.settings_set`, for new records | `notification.sent`, `notification.acknowledged`, `notifications.settings_set` |
| An event endpoint's action prefixes naming an old word, such as `proposal.` or `run.error` | Kept, with the new name added after each when the database is migrated, so new events still reach it |
| The console's Notices page, `/notices`; the guide's `notices.html` | Notifications, `/notifications`; `notifications.html`, which the old address redirects to |
| Rust client `notices`, `send_notice`, `acknowledge_notices`, `notice_feed`, `Notice` and the rest | `notifications`, `send_notification`, `acknowledge_notifications`, `notification_feed`, `Notification` and the rest |
| The API's tags `wakes`, `at-once`, `access`, `together`, `telling`, and their reference pages `api/wakes.html` and the rest | `durable-runs`, `concurrent-runs`, `access-control`, `rooms-and-briefs`, `notifications`, the titles of their pages; the pages move with them, and the old addresses redirect |
| Compose's and `deploy/install.sh`'s settings `AF_ORIGIN`, `AF_VERSION`, `AF_MODEL_URL`, `AF_MODEL_KEY`, `AF_DATA` and the rest | `FELLA_` with the same rest, but `AF_HOME`, which is `FELLA_INSTALL_DIR` since `FELLA_HOME` is `fella`'s own folder. Rename them in `deploy/.env`; `init.sh` and `install.sh` name each old one they find |

**Going back:** this release migrates the database to schema version 63, which renames the stored outcomes, scopes and escalation kinds. A release before it cannot run on that database, so `fella update` cannot roll back past it.

## 0.1.0

The first release: the server, its API `/v1`, `fella`, and the SDKs for TypeScript and Python. [docs/features.md](docs/features.md) describes each feature.

- **Execution:** sandboxed agents with the harness you choose, durable runs started by webhooks, events, schedules and signals, and runs side by side under limits.
- **Control:** keys held by the broker and never inside a sandbox, approvals decided with a passkey, budgets, a hash-chained audit log, and scoped API keys.
- **Context:** tools from connectors, MCP servers, programs and webhooks; memory between runs; files.
- **Collaboration:** notices, and people and teams.
- **Running it:** `fella` on a Mac or Linux, Docker Compose, a Helm chart, sandbox hosts apart from the server, and hosts started on demand on Hetzner Cloud that call the model through the server.
- **Packages:** `fella` for Apple silicon Macs and for Linux on x86-64 and arm64, with a Homebrew formula; images for both architectures at `ghcr.io/agentfellows`; the SDKs' package files attached to the release.
