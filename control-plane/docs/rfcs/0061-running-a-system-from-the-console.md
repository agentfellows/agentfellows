# RFC 0061: Running a system from the console

**Status:** Accepted, 2026-12-09; built, its last step, the insights, on 2026-12-11.

## In one paragraph

RFC 0060 gave `fella-server` a console: pages for the people who run a system, at the server's address. This RFC makes it the place an administrator runs and looks after a system from, as a broker's console is for a message broker. Any operator can stop every agent from any page, and the console says so on every page until it is cleared. People get roles, admin, operator or viewer, that the server holds and the console follows. An admin makes, rotates and revokes the API keys applications use, each with who made it, when it was last used and when it expires. Each person manages their own passkeys, recovery codes and sessions, and an admin can send a person a new sign-in link when their passkey cannot be used, such as after the server's address changed. Admins are told when someone uses the way in from the server's shell, changes a role or makes a key that can make keys. The server warns when its address cannot carry passkeys, and the guide says how to choose one. The console's menu is grouped by what people do, and it gains pages for work that waits for a time or a signal, escalations, model providers, where events are sent, and the server's health, each on routes `/v1` already has.

## Words used here

- **Administrator, admin:** a person who sets a system up and decides who may use it.
- **Operator:** a person who runs a system day to day: follows runs, decides what waits for a person, answers escalations, stops agents when something is wrong.
- **Viewer:** a person who reads and does not act.
- **Stop every agent:** the `stop_all` hold: every run stopped, and new ones refused until it is cleared.
- **API key:** what an application sends to `/v1`, `af_` and 64 hex digits. The server keeps its SHA-256 hash and its prefix, never the key.
- **Passkey:** what a person signs in with, on their device. It belongs to one domain.
- **Break-glass:** getting into a system when nobody can sign in, from a shell on the server.

## Why

Developers build their applications and agents' work on `/v1` and the SDK. The people who run what they built need pages no application writes for itself: a way to stop agents at once, who may use the system, the keys applications hold, what runs when, what went wrong, and whether the server is well. RFC 0060 built the first of these. Five gaps remain.

1. **Stopping every agent has no button.** The server has the `stop_all` hold (`POST /v1/holds`), which stops every run and refuses new ones. The console has no way to set it, so a person who sees agents doing harm needs code or a key to stop them.
2. **Every person can do everything.** A person's passkey session may use every scope in its project (`Caller::needs` in `server/src/lib.rs`). A reviewer who only approves proposals can also make API keys, change connections and remove people.
3. **API keys have no page.** Applications' keys are made and revoked only through the API, with a key. An administrator who finds a key in a public repository needs code to revoke it, and no key says who made it or whether it is still used.
4. **Signing in has no recovery after a change.** The console has no page to add a passkey, so a person who signed in with a recovery code cannot put a new passkey on their account, and recovery codes run out. When the server's address moves to another domain, every passkey stops working, and the only way back is `fella-server invite`, which makes a new person.
5. **Operations have no pages.** `/v1` answers schedules, timers, waits, wakes, escalations, provider profiles, tiers, the event endpoint and the server's parts, but the console shows only counts of some of them on the Overview.

## How others do it

- **Message broker consoles** (Kafka's, RabbitMQ's management plugin) list topics or queues, consumers and their lag, and the credentials clients use, with roles that separate who reads from who changes.
- **Grafana** has Admin, Editor and Viewer roles for its people, and service account tokens for programs, managed on their own page, shown once.
- **GitHub** shows each personal access token's scopes, when it was last used and when it expires, and an organisation can require its tokens to expire.
- **Temporal Cloud** gives its API keys an expiry date, so rotating one is making a new key and revoking the old.
- **Prefect** and **Temporal** show scheduled and waiting work beside the runs, with a run's next time.
- **A stop for everything** is a common ask of systems that act on their own, from automations to industrial control: an agent acting on outside systems can do harm faster than a person can find its run.
- **Identity:** larger organisations sign people in through their identity provider (SAML or OpenID Connect) and remove leavers there, with SCIM. Self-hosted tools commonly start with their own sign-in and add an identity provider later.

Three roles for people, tokens for programs on a page of their own with "last used" and an expiry, and alerts on changes to access are common to them.

## The design

### 1. Stopping every agent

- **A button in the console's header, Stop every agent,** for operators and admins, on every page. It asks for a reason and a confirmation, then sets the `stop_all` hold. Stopping asks for no passkey: it is the safe direction, and it must be quick.
- **A banner on every page** while the hold is set: who stopped them, when, and why, for every role. The same banner shows a group paused by a `paused` hold, naming the group.
- **Resuming** clears the hold, by an operator or admin, with a sign-in from the last 10 minutes. The server asks for it on `DELETE /v1/holds/{id}` for a person's session; an application's key is unchanged.
- **Every person is told** when every agent is stopped and when they are resumed, through notices, marked urgent.
- Recorded as today: `hold.set`, `run.stopped` for each run, and `hold.cleared`.

### 2. Roles for people

Each person has one role in their project:

| Role | May |
|---|---|
| `admin` | Everything: people and their roles, API keys, setup, and all an operator may |
| `operator` | Read everything; stop every agent and resume them; start and stop runs; wake agents and send signals; decide proposals with a passkey; answer and end escalations; work with files and correct memory |
| `viewer` | Read everything; decide nothing |

- **Held by the server.** A role is a set of scopes. `Caller::needs` checks a person's scope against their role, as it checks a key's against its scopes. A device's session keeps its own narrower set, now within the person's role.
- **The first person is an admin.** `fella-server invite` makes an admin. An invite from a signed-in admin names the role; an operator or viewer cannot invite.
- **At least one admin.** The last admin cannot be removed or given another role.
- **Existing people become admins** when the server is upgraded, so nothing a person does today is refused after it.
- **`GET /v1/me`** answers the signed-in person, their role and the scopes it holds. The console hides what the role may not do; the server refuses it either way.
- **Changing a role** is `PUT /v1/people/{id}/role`, an admin's alone, with a sign-in from the last 10 minutes, recorded as `person.role_changed` with the role before and after.
- **What a viewer reads:** runs' status, cost and events, approvals, the audit log and setup. Not files' contents, memory's records or runs' prompts and output, which may hold what customers wrote; an operator and an admin read those.

The organisation's roles (`/v1/roles`) stay as they are: they describe what a member does in the organisation and what an agent in it starts with. The new roles say what a person may do in the system. The guide names them "access" on the People page to keep the two apart.

### 3. API keys

A page, **API keys**, for admins:

- **The list:** each key's name, prefix, scopes, who made it, when it was made, when it was last used, when it expires, and whether it is revoked. Never the key. Keys unused for 90 days and keys expiring within 14 days come first, marked.
- **Make a key:** a name, scopes chosen by area, with three starting points (read only; run agents, `runs:start`, `signals:send` and the reads they need; everything the admin's role holds), and an expiry: 90 days, a year, a date, or none. The console chooses a year first. The key is shown once, with a button to copy it, and a line saying it is not shown again.
- **Rotate:** makes a key with the same name, scopes and expiry, shown once, and leaves the old one working until the admin revokes it, so an application changes its key without stopping.
- **Revoke** at once, with a confirmation naming the key.

The server adds to a key:

- **`made_by`:** the person or key that made it. A key made by `fella init` or `fella-server init` says so.
- **`last_used_at`:** written when a request with the key is answered, at most once a minute for each key, so a busy application adds no write per request.
- **`expires_at`:** optional; past it, a request with the key is refused with `key_expired`. Keys made before this RFC have none. Every admin is told 14 days and 1 day before a key expires.

Where an application keeps its key is its own: an environment file that is not committed, its CI's secrets, a Kubernetes Secret or a cloud's secret manager. The guide says so on the API keys page.

Keys stay distinct from the services' keys agents use, which the key broker holds and the Connections page manages. The two pages link to each other with a line on which is which.

### 4. A person's own sign-in

A page, **Your sign-in**, from the person's name at the foot of the menu:

- **Passkeys:** the person's passkeys, each with its name, when it was made and when it was last used; **add a passkey** (`/v1/passkeys/add/start` and `finish`), for a new device or a new address; **remove one**, through a new `DELETE /v1/passkeys/{id}`, refused for the person's last passkey.
- **Recovery codes:** how many are left; **new codes** (`POST /v1/recovery-codes`), shown once, the old ones stopped.
- **Sessions:** each open session, the current one marked; **end one** (`DELETE /v1/sessions/{id}`).

Adding or removing a passkey and making codes need a sign-in from the last 10 minutes, as today.

### 5. A new sign-in link for the same person

When a person's passkeys cannot be used, because the device is lost or the server's address moved to another domain, an admin sends them a new sign-in link that keeps them the same person: their history, their role, their notices.

- **In the console:** on the People page, an admin's **Send a new sign-in link** on a person, `POST /v1/people/{id}/sign-in-link`. The link is shown once, good once within 24 hours, and makes a passkey for that person.
- **From a shell, for break-glass:** `fella-server sign-in-link PERSON`, by name or id, printing the same link. It works when nobody can sign in, as `fella-server invite` does today.
- **What happens to the old passkeys** is the admin's choice when making the link: kept, after an address move, or removed with the person's recovery codes and sessions, after a lost or stolen device.
- Recorded as `person.sign_in_link_made`, with who made it and whether the old ways were removed.

### 6. Admins told of changes to access

The audit log records every change to who may act. Some are told as well, at once, to every admin, through notices:

| What happened | Told |
|---|---|
| `fella-server invite` or `fella-server sign-in-link` run from a shell | Urgent, naming the person |
| A sign-in link made in the console | Naming who made it and for whom |
| A role changed, or a person removed | Naming the role before and after |
| A key made with `keys:write` or `people:write` | Naming the key and who made it |
| A key expiring in 14 days, and in 1 | Naming the key |
| Every agent stopped, or resumed | To every person, urgent (section 1) |

A notice opens the audit log at the event. The server sends them, so a change made through the API with a key is told as one made in the console is.

### 7. The server's address

Passkeys work only at `https://` with a domain name, or at `localhost`.

- **A warning at start:** `fella-server serve` warns when `FELLA_ORIGIN` is `http://` on any host but `localhost`, or names an IP address, `127.0.0.1` included, since browsers make no passkeys at an IP address: people cannot make passkeys there. The server still starts, for tests and tunnels.
- **The sign-in page explains a failed ceremony:** when the browser refuses a passkey because the page's address is not the server's origin, the page says which address to open.
- **The guide gains "Choosing the console's address"** on the Console page: an `https://` address with a domain, set before anyone is invited; `FELLA_PASSKEY_DOMAIN` set to the parent domain, so a later move to another name under it keeps passkeys working; and, when the domain changes after all, a new sign-in link for each person (section 5).
- The compose and Helm guides link to it where they set `AF_ORIGIN` and `origin`.

### 8. The menu, grouped

The menu's pages, under four headings in plain words:

| Heading | Pages |
|---|---|
| Operate | Overview, Approvals, Runs, Escalations, Scheduled work |
| Maintain | Agents, Memory, Files, Tools, Connections, Models, Budgets |
| Govern | People, API keys, Audit log, Events out |
| Server | Health |

A heading is shown when the person's role may open one of its pages. Stop every agent stays in the header, outside the menu.

### 9. Pages for operations

Each on routes `/v1` has today, with the actions the role allows:

- **Scheduled work:** schedules with their next time and time zone, timers soonest first, and waits with how each stands; a schedule or timer set or removed, a wait removed, a signal sent. Below, the latest wakes and the shifts that answered them.
- **Escalations:** open ones first, each with its steps; answered, ended or marked seen. The escalation policies and the limits on the server's own kinds, read, and set by an admin.
- **Models:** provider profiles and what each tier runs on; a profile added or changed and a tier set, by an admin. The profile's key is named by its environment variable and never shown.
- **Events out:** where the project's events are sent and how delivery stands; set or stopped by an admin, with a new webhook secret shown once.
- **Health:** each part of the server and whether it is well (`/v1/health/parts`), and the counters `/v1/metrics` answers since the server started, as they stand now. Their history belongs to the system that scrapes `/v1/metrics`, such as Prometheus with Grafana; the page links to the guide on scraping it and draws no charts of its own.

### 10. Later: insights for agents

The Overview's insights (RFC 0060, section 6) add up spend, runs by outcome, run times and decisions. Operators of agents also look for what this RFC does not yet add, each a later addition to `GET /v1/insights` and a sentence on the Overview when it changes:

- **Tool calls that fail,** by tool and by connection, against the week before. Built on 2026-12-11: `GET /v1/insights` answers `tool_calls`, each tool's calls that ran and those that failed by day, with the connection of a connector's tool; the Overview says when a connection's or a tool's share of failures rose by a fifth, with two failures at least, as for an agent's runs.
- **How long proposals wait** for a person, and the share decided after a day. Built on 2026-12-11: each day's decisions answer `waited_over_a_day`; the Overview says when the share decided after a day rose by a fifth, with two at least, and when two or more expired undecided, more than the week before. Either leaves out the sentence on approvals that waited an hour.
- **Calls refused,** by the guardrails, by a budget, or by a connection's limits. Built on 2026-12-11: `GET /v1/insights` answers `refused_calls`, by day and tool, with the reason (`guardrail` with its rule, `connection_limits`, or `outside_content`, RFC 0050). A budget refuses runs, not calls: those are the runs whose outcome is `budget`. The Overview says when a guardrail's rule, a connection's limits or the rule on outside content refused at least three calls and twice the week before, and the same for runs a budget stopped. A refusal has no share to take, since one guardrail may cover every tool, so the rule is on the count.

Each is its own step after this RFC's, with its RFC 0060 section amended.

## Not in this RFC

- **Signing in through an identity provider** (SAML or OpenID Connect) and removing people through it (SCIM). Organisations that keep their people in one place will ask for it. It is a later RFC, built on this one's roles: a group in the identity provider names a role here.
- **Roles for one agent or one group of agents.** A role holds in the whole project.

## What does not change

- `/v1` for applications: keys keep their scopes, and every route a key may call today it may call after. A key made before this RFC never expires.
- Sessions, passkey ceremonies, the 10-minute rule and deciding a proposal with a passkey.
- `fella-server invite`, which now makes an admin.
- The organisation's roles, grades and groups.

## Steps

1. **Stop every agent.** The header's button, the banner, resuming with a recent sign-in, and every person told. Exit: an operator stops every agent from the Runs page; a running run ends stopped; a new run is refused; every page shows the banner until the operator resumes them.
2. **Roles.** Roles held by the server, existing people as admins, `GET /v1/me`, roles chosen when inviting and changed on the People page, and the console hiding what a role may not do. Exit: a viewer's session is refused making a key, and the viewer's console shows no button for it.
3. **API keys.** The page, `made_by`, `last_used_at` written at most once a minute, `expires_at`, rotating. Exit: an admin makes a read-only key that expires tomorrow, uses it once, sees who made it and when it was last used, rotates it, and revokes the old one; the next request with the old key is refused, and with the new one after its expiry.
4. **Signing in.** Your sign-in, `DELETE /v1/passkeys/{id}`, the sign-in link in the console and `fella-server sign-in-link`, the start warning, the sign-in page's explanation and the guide's section. Exit: on a server whose `FELLA_ORIGIN` moved to a new domain, a person signs in with a link `fella-server sign-in-link` printed and is the same person, with their history.
5. **Admins told.** The notices of section 6. Exit: running `fella-server sign-in-link` makes an urgent notice for every admin that opens the audit log at it.
6. **The menu, grouped.**
7. **Operations pages,** one at a time: scheduled work, escalations, models, events out, health.
8. **Later:** the insights of section 10, one at a time. All three are built.

Each step's pages are tried in a browser against a server started as the compose test starts one.

## Exit criteria

- An operator stops every agent in two clicks from any page, and every person sees that they are stopped.
- An operator can run the system for a day without an admin, and cannot change who may use it or its keys.
- A leaked API key is revoked from the console in under a minute, by someone who writes no code, who sees who made it.
- A person whose passkey no longer works is back in as themselves with one link, from the console or from a shell, and every admin is told.

## Decided

1. **Three fixed roles,** admin, operator and viewer, rather than roles made of scopes: enough for most systems, and read without knowing scopes. Roles made of scopes can come later from these.
2. **Old passkeys after a sign-in link:** the admin chooses, with "remove them" chosen first, since a lost device is the more common case.
3. **Keys expire:** every key the console makes has an expiry, a year unless the admin chooses another or none. Keys made before have none.
4. **An `http://` origin on a public host** gets a warning at start, and the server still starts, so a server reached through an SSH tunnel at `localhost` keeps working.
5. **Every role reads the audit log:** reading what happened is part of looking after a system.
6. **A viewer reads** runs' status, cost and events, approvals, the audit log and setup, and not files' contents, memory's records or runs' prompts and output (section 2).
7. **Operators and admins stop every agent,** without a passkey, so stopping is never slowed. A viewer cannot, since no viewer could undo it.
