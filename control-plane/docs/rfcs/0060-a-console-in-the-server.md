# RFC 0060: A console in the server

**Status:** Accepted, 2026-12-07; built. Rooms and briefs stay out of the console by decision of 2026-12-09.

## In one paragraph

The server answers `/v1` and nothing else: at its address, a browser gets `not found`. A person who installs AgentFellows on a server has no page to see what their agents are doing, decide what waits for them, or invite a colleague, until they write an application of their own. This RFC adds a console that `fella-server` serves at its address: a person joins and signs in with a passkey, watches runs as they happen, decides proposals, pauses and resumes agents, starts a run, reads the audit log and invites people. It is built on `/v1` alone, as any application is, and it can be turned off.

## Words used here

- **The console:** pages served by `fella-server` at `/`, for the project's people.
- **A person's session:** what a passkey sign-in gives, `fs_` and 64 hex digits, sent as a bearer token. It lasts 12 hours and is renewed while used (RFC 0010). A step that changes who may act needs a sign-in from the last 10 minutes.
- **The origin:** `FELLA_ORIGIN`, the address people open. Passkeys belong to its domain.

## Why

Self-hosting now takes one compose file or one Helm chart. What a person gets at the end is an API key and a server that answers JSON. To see a run they read `/v1/runs/{id}/ag-ui` with `curl`; to approve a proposal they need an application that runs the passkey ceremony. The news-desk example has such a page, but it is an example, tied to its own agent and tools.

Every system needs the same few pages: what is running, what waits for a person, what was spent, who did what. Each application writing them again is the work AgentFellows exists to take away. The site's "Agent UI" names run events for an application's own page; people reading it expect a page they can open.

## How others do it

- **Prefect** serves its UI from the same process as its API, at the same port. Installing the server gives the UI.
- **n8n** serves its editor from its main process, behind its own sign-in.
- **Temporal** runs its UI as a separate server that reads the cluster's API, deployed beside it.

Serving from the server's own process is what a person installing one compose file expects. A separate deployment is one more part to run, secure and upgrade.

## The design

### 1. Served at the server's address

`fella-server serve` answers `/` and every path outside `/v1` with the console's pages. The pages are files built into the program at compile time, so the server needs nothing beside it and every release's console matches its API. `/v1` is unchanged.

Since the console is served at `FELLA_ORIGIN`, passkeys made on it belong to that origin, with no setting to add.

`FELLA_CONSOLE=off` turns it off: `/` answers `not found`, as today.

### 2. Joining and signing in

- **The first person.** On a new system nobody has a passkey. `fella-server invite NAME` prints a link, `ORIGIN/join#INVITE`, good once within 24 hours, as `POST /v1/people` makes it. The person opens it, makes a passkey on their device and is signed in. The API key is never typed into a page.

  ```sh
  docker compose exec server fella-server invite "Ada Lovelace"
  ```

- **Others.** A signed-in person invites from the People page; the invite link is shown once to pass on.
- **Signing in** is the passkey ceremony, `POST /v1/passkeys/sign-in/start` and `finish`, with no person named: the browser offers the passkeys it holds for the address, and the passkey's user handle, the person's id, says whose it is. Its signature is then checked against that person's passkeys alone. New passkeys are asked to be ones the browser can find by itself (`residentKey: preferred`); a security key that cannot is still accepted, and its person signs in through an application that names them, as before. The session is kept in the tab's `sessionStorage` and sent as a bearer token. It ends when the tab closes, when the person signs out (`POST /v1/sign-out`) or after 12 hours unused.
- **Steps that need a recent sign-in,** such as inviting, ask for the passkey again when the server answers `sign_in_again`.

### 3. What it shows

The first version reads the project and does what a person on duty does. Each page calls only `/v1`.

| Page | What it shows | What a person does |
|---|---|---|
| Overview | Runs going now, proposals waiting, open escalations, today's spend against budgets, the health of the server's parts | Opens any of them |
| Runs | The project's runs, newest first, by agent, status and label | Opens one |
| A run | Its events as they happen (`/v1/runs/{id}/ag-ui`): text, tool calls and their results, proposals, cost. Its prompt and output | Stops it |
| Approvals | Proposals waiting, with what the call would do | Approves or declines with a passkey (`decide/start`, `decide/finish`) |
| Agents | Each agent's status, harness, model and spend today. An agent's settings and revisions, read-only | Pauses, resumes, starts a run with a task |
| Audit log | The chain, newest first, searched by area and text | Verifies the chain (`/v1/audit/verify`) |
| People | The project's people; the person's own passkeys and sessions | Invites, removes a person who left, ends a session |

Editing agents' settings, tools, connections, budgets, files and memory come later, each as a step of its own (Steps). Rooms and briefs stay out of the console (Steps).

### 4. How it is built

- **Its own folder,** `console/`, with its own README and tests, using the server only through `/v1`, as the repository's rule for products asks.
- **No framework and no build step.** Plain JavaScript modules, type-checked in CI with `tsc --checkJs` against the SDK's types. `cargo build` needs no Node.
- **The run page** follows `GET /v1/runs/{id}/ag-ui` with `known` and `wait`, as the guide's Agent UI page shows.

### 5. Security

- **Content Security Policy** on every page: scripts, styles and connections from the server's own origin only, no inline script, `frame-ancestors 'none'`. No script, font or image from another origin.
- **No API key in the browser.** The console acts only as a person, with a passkey session, so the audit log names who did each thing.
- **What a session may do is the server's,** checked by `/v1` as for any client. The console hides what a person may not do, and the server refuses it.
- **Deciding a proposal** keeps its own passkey ceremony (RFC 0011): a session alone does not approve.

### 6. Insights on the Overview

Added on 2026-12-07. The Overview also says how the project has been going, over the last 7 or 30 days:

| Chart | What it answers |
|---|---|
| Spend per day, by agent | Where the money goes |
| Runs per day, by outcome | Whether the agents finish their work |
| Decisions per day, approved, declined and expired, with how long they waited | Whether people hold the agents up |
| Run time by agent, the median and the slowest tenth | Which agent is slow |

Above the charts, a few sentences found by fixed rules, each linking to the runs, approvals, budgets, tools or connections behind it: an agent whose failures rose against the week before, a budget nearly spent, approvals that waited more than an hour, and, amended on 2026-12-11 (RFC 0061, section 10), a connection's or a tool's calls failing more than the week before, a larger share of approvals decided after more than a day, approvals that expired undecided, and calls refused by a guardrail, a connection's limits or the rule on outside content, or runs stopped by a budget, at least twice the week before. The rules and their words are the console's; no model writes them.

The server adds them up. `GET /v1/insights?days=N` (1 to 90, 30 unless given), with `runs:read`, answers the totals by UTC day and agent from the runs, the ledger, the proposals and the runs' tool calls, those refused among them, so a page never pages through every run. Notional costs are left out, as budgets leave them out. Applications read the same totals for their own pages.

The charts are SVG drawn by the console's own script: no chart library, under the same Content Security Policy.

## What does not change

- `/v1`, its scopes and its sessions.
- An application keeps writing its own pages with the SDK and run events.
- The news-desk example stays as an example of an application's own page.

## Steps

1. **Served, joined, signed in.** The server serves `/`, `fella-server invite`, joining with a passkey, signing in and out, the Overview. Exit: on a fresh compose install, a person runs `invite`, opens the link, makes a passkey and sees the Overview.
2. **Runs and approvals.** The Runs and run pages, live, with stopping; the Approvals page with the passkey ceremony. Exit: the quickstart's run is watched as it happens; a news-desk proposal is approved from the console.
3. **Agents, audit log and people.** Pausing, resuming and starting runs; searching and verifying the chain; inviting and removing people; ending sessions.
4. **Insights.** `GET /v1/insights` and the Overview's charts and sentences (section 6). Exit: on a project with a month of runs, the Overview shows its spend, outcomes, decisions and run times, and each sentence opens what it is about.
5. **Later, one at a time:** editing an agent's settings, tools and MCP servers, connections, budgets and limits, files, memory. Rooms and briefs, first planned here, stay out, decided 2026-12-09: the console is for the people who run and look after a system, and talking with agents or handing them work belongs to the applications built on it, through the API.

Each step's pages are tested in a browser in CI, against a server started as the compose test starts one.

## Exit criteria

- A person who installed with compose or Helm reaches a working console with one command, `invite`, and a passkey.
- Every page works with `FELLA_CONSOLE` unset, and `/` answers `not found` with it `off`.
- No page loads anything from another origin, and the Content Security Policy is checked in a test.

## Questions

1. **Its name.** "Console" says what it is: a place to act, not only to look. The site's menu says "Agent UI", which the guide uses for run events. Recommended: "Console" in the product, and "Agent UI" renamed "Run events" in the guide.
2. **Where the session is kept.** Recommended: the tab's `sessionStorage`, as the news-desk example does, with the Content Security Policy guarding it. The other way is an `HttpOnly` cookie, out of a script's reach, which then needs protection against cross-site requests that bearer tokens do not.
3. **The first person.** Recommended: `fella-server invite`, run where the server runs. The other way is a page that takes the API key once to make the first invite, which puts the key in a browser.
4. **A console and an application's own page.** Passkeys belong to one origin's domain. An application with pages at another address, such as `app.example.com` beside `agents.example.com`, needs both under one domain, with the passkeys' relying party set to it (`example.com`). Recommended: a setting for the relying party's domain, in step 1, and the guide saying when it is needed.
5. **Plain JavaScript or TypeScript.** Recommended: plain modules type-checked in CI, so the server builds without Node. The other way is TypeScript compiled by a step in the release, with its output built into the program.

## Decisions

Accepted on 2026-12-07, each question as recommended:

1. "Console" in the product; the guide's "Agent UI" page is renamed "Run events". First accepted as "Dashboard", renamed before any release, since its pages approve, stop, pause and invite as well as show.
2. The session is kept in the tab's `sessionStorage`.
3. The first person is invited with `fella-server invite`.
4. `FELLA_PASSKEY_DOMAIN` sets the passkeys' domain and `FELLA_PASSKEY_ORIGINS` the other addresses where they are used, in step 1.
5. Plain JavaScript modules, their types checked in CI.

Amended on 2026-12-07: insights on the Overview (section 6), as step 4, before the pages that edit.
