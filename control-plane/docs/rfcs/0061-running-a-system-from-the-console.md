# RFC 0061: Running a system from the console

**Status:** Proposed, 2026-12-09.

## In one paragraph

RFC 0060 gave `fella-server` a console: pages for the people who run a system, at the server's address. This RFC makes it the place an administrator runs and looks after a system from, as a broker's console is for a message broker. People get roles, admin, operator or viewer, that the server holds and the console follows. An admin makes and revokes the API keys applications use. Each person manages their own passkeys, recovery codes and sessions, and an admin can send a person a new sign-in link when their passkey cannot be used, such as after the server's address changed. The server warns when its address cannot carry passkeys, and the guide says how to choose one. The console's menu is grouped by what people do, and it gains pages for work that waits for a time or a signal, escalations, model providers, where events are sent, and the server's health, each on routes `/v1` already has.

## Words used here

- **Administrator, admin:** a person who sets a system up and decides who may use it.
- **Operator:** a person who runs a system day to day: follows runs, decides what waits for a person, answers escalations.
- **Viewer:** a person who reads and does not act.
- **API key:** what an application sends to `/v1`, `af_` and 64 hex digits. The server keeps its SHA-256 hash and its prefix, never the key.
- **Passkey:** what a person signs in with, on their device. It belongs to one domain.
- **Break-glass:** getting into a system when nobody can sign in, from a shell on the server.

## Why

Developers build their applications and agents' work on `/v1` and the SDK. The people who run what they built need pages no application writes for itself: who may use the system, the keys applications hold, what runs when, what went wrong, and whether the server is well. RFC 0060 built the first of these. Four gaps remain.

1. **Every person can do everything.** A person's passkey session may use every scope in its project (`Caller::needs` in `server/src/lib.rs`). A reviewer who only approves proposals can also make API keys, change connections and remove people.
2. **API keys have no page.** Applications' keys are made and revoked only through the API, with a key. An administrator who finds a key in a public repository needs code to revoke it.
3. **Signing in has no recovery after a change.** The console has no page to add a passkey, so a person who signed in with a recovery code cannot put a new passkey on their account, and recovery codes run out. When the server's address moves to another domain, every passkey stops working, and the only way back is `fella-server invite`, which makes a new person.
4. **Operations have no pages.** `/v1` answers schedules, timers, waits, wakes, escalations, provider profiles, tiers, the event endpoint and the server's parts, but the console shows only counts of some of them on the Overview.

## How others do it

- **Message broker consoles** (Kafka's, RabbitMQ's management plugin) list topics or queues, consumers and their lag, and the credentials clients use, with roles that separate who reads from who changes.
- **Grafana** has Admin, Editor and Viewer roles for its people, and service account tokens for programs, managed on their own page, shown once.
- **GitHub** shows each personal access token's scopes, when it was last used and when it expires, and lets its owner revoke it.
- **Prefect** and **Temporal** show scheduled and waiting work beside the runs, with a run's next time.

Three roles for people, tokens for programs on a page of their own, and "last used" on each token are common to them.

## The design

### 1. Roles for people

Each person has one role in their project:

| Role | May |
|---|---|
| `admin` | Everything: people and their roles, API keys, setup, and all an operator may |
| `operator` | Read everything; start and stop runs; wake agents and send signals; decide proposals with a passkey; answer and end escalations; work with files and correct memory |
| `viewer` | Read everything; decide nothing |

- **Held by the server.** A role is a set of scopes. `Caller::needs` checks a person's scope against their role, as it checks a key's against its scopes. A device's session keeps its own narrower set, now within the person's role.
- **The first person is an admin.** `fella-server invite` makes an admin. An invite from a signed-in admin names the role; an operator or viewer cannot invite.
- **At least one admin.** The last admin cannot be removed or given another role.
- **Existing people become admins** when the server is upgraded, so nothing a person does today is refused after it.
- **`GET /v1/me`** answers the signed-in person, their role and the scopes it holds. The console hides what the role may not do; the server refuses it either way.
- **Changing a role** is `PUT /v1/people/{id}/role`, an admin's alone, with a sign-in from the last 10 minutes, recorded as `person.role_changed` with the role before and after.

The organisation's roles (`/v1/roles`) stay as they are: they describe what a member does in the organisation and what an agent in it starts with. The new roles say what a person may do in the system. The guide names them "access" on the People page to keep the two apart.

### 2. API keys

A page, **API keys**, for admins:

- **The list:** each key's name, prefix, scopes, when it was made, when it was last used, and whether it is revoked. Never the key.
- **Make a key:** a name, and scopes chosen by area, with three starting points: read only, run agents (`runs:start`, `signals:send` and the reads they need), and everything the admin's role holds. The key is shown once, with a button to copy it, and a line saying it is not shown again.
- **Revoke** at once, with a confirmation naming the key.

The server adds **`last_used_at`** to a key: written when a request with the key is answered, at most once a minute for each key, so a busy application adds no write per request. The list sorts keys unused for 90 days or more to the top, marked.

Where an application keeps its key is its own: an environment file that is not committed, its CI's secrets, a Kubernetes Secret or a cloud's secret manager. The guide says so on the API keys page.

Keys stay distinct from the services' keys agents use, which the key broker holds and the Connections page manages. The two pages link to each other with a line on which is which.

### 3. A person's own sign-in

A page, **Your sign-in**, from the person's name at the foot of the menu:

- **Passkeys:** the person's passkeys, each with its name, when it was made and when it was last used; **add a passkey** (`/v1/passkeys/add/start` and `finish`), for a new device or a new address; **remove one**, through a new `DELETE /v1/passkeys/{id}`, refused for the person's last passkey.
- **Recovery codes:** how many are left; **new codes** (`POST /v1/recovery-codes`), shown once, the old ones stopped.
- **Sessions:** each open session, the current one marked; **end one** (`DELETE /v1/sessions/{id}`).

Adding or removing a passkey and making codes need a sign-in from the last 10 minutes, as today.

### 4. A new sign-in link for the same person

When a person's passkeys cannot be used, because the device is lost or the server's address moved to another domain, an admin sends them a new sign-in link that keeps them the same person: their history, their role, their notices.

- **In the console:** on the People page, an admin's **Send a new sign-in link** on a person, `POST /v1/people/{id}/sign-in-link`. The link is shown once, good once within 24 hours, and makes a passkey for that person.
- **From a shell, for break-glass:** `fella-server sign-in-link PERSON`, by name or id, printing the same link. It works when nobody can sign in, as `fella-server invite` does today.
- **What happens to the old passkeys** is the admin's choice when making the link: kept, after an address move, or removed with the person's recovery codes and sessions, after a lost or stolen device.
- Recorded as `person.sign_in_link_made`, with who made it and whether the old ways were removed.

### 5. The server's address

Passkeys work only at `https://` with a domain name, or at `localhost`.

- **A warning at start:** `fella-server serve` warns when `FELLA_ORIGIN` is `http://` on any host but `localhost` or `127.0.0.1`, or names an IP address: people cannot make passkeys there. The server still starts, for tests and tunnels.
- **The sign-in page explains a failed ceremony:** when the browser refuses a passkey because the page's address is not the server's origin, the page says which address to open.
- **The guide gains "Choosing the console's address"** on the Console page: an `https://` address with a domain, set before anyone is invited; `FELLA_PASSKEY_DOMAIN` set to the parent domain, so a later move to another name under it keeps passkeys working; and, when the domain changes after all, a new sign-in link for each person (section 4).
- The compose and Helm guides link to it where they set `AF_ORIGIN` and `origin`.

### 6. The menu, grouped

The menu's pages, under four headings in plain words:

| Heading | Pages |
|---|---|
| Operate | Overview, Approvals, Runs, Escalations, Scheduled work |
| Maintain | Agents, Memory, Files, Tools, Connections, Models, Budgets |
| Govern | People, API keys, Audit log, Events out |
| Server | Health |

A heading is shown when the person's role may open one of its pages.

### 7. Pages for operations

Each on routes `/v1` has today, with the actions the role allows:

- **Scheduled work:** schedules with their next time and time zone, timers soonest first, and waits with how each stands; a schedule or timer set or removed, a wait removed, a signal sent. Below, the latest wakes and the shifts that answered them.
- **Escalations:** open ones first, each with its steps; answered, ended or marked seen. The escalation policies and the limits on the server's own kinds, read, and set by an admin.
- **Models:** provider profiles and what each tier runs on; a profile added or changed and a tier set, by an admin. The profile's key is named by its environment variable and never shown.
- **Events out:** where the project's events are sent and how delivery stands; set or stopped by an admin, with a new webhook secret shown once.
- **Health:** each part of the server and whether it is well (`/v1/health/parts`), with the counters `/v1/metrics` answers since the server started.

## What does not change

- `/v1` for applications: keys keep their scopes, and every route a key may call today it may call after.
- Sessions, passkey ceremonies, the 10-minute rule and deciding a proposal with a passkey.
- `fella-server invite`, which now makes an admin.
- The organisation's roles, grades and groups.

## Steps

1. **Roles.** Roles held by the server, existing people as admins, `GET /v1/me`, roles chosen when inviting and changed on the People page, and the console hiding what a role may not do. Exit: a viewer's session is refused making a key, and the viewer's console shows no button for it.
2. **API keys.** The page, and `last_used_at` written at most once a minute. Exit: an admin makes a read-only key, uses it once, sees when it was last used, and revokes it; the next request with it is refused.
3. **Signing in.** Your sign-in, `DELETE /v1/passkeys/{id}`, the sign-in link in the console and `fella-server sign-in-link`, the start warning, the sign-in page's explanation and the guide's section. Exit: on a server whose `FELLA_ORIGIN` moved to a new domain, a person signs in with a link `fella-server sign-in-link` printed and is the same person, with their history.
4. **The menu, grouped.**
5. **Operations pages,** one at a time: scheduled work, escalations, models, events out, health.

Each step's pages are tried in a browser against a server started as the compose test starts one.

## Exit criteria

- An operator can run the system for a day without an admin, and cannot change who may use it or its keys.
- A leaked API key is revoked from the console in under a minute, by someone who writes no code.
- A person whose passkey no longer works is back in as themselves with one link, from the console or from a shell.

## Questions

1. **Three roles, or roles made of scopes.** Recommended: the three fixed roles, enough for most systems and easy to read. The other way lets an admin make roles of any scopes, as keys have, at the cost of a page that explains scopes to people.
2. **Old passkeys after a sign-in link.** Recommended: the admin chooses, with "remove them" chosen first, since a lost device is the more common case. The other way always keeps them, which is simpler and leaves a stolen device signed in until someone removes its passkey.
3. **Keys that expire.** Recommended: not in this RFC; "last used" and the list's marking of unused keys first. Expiry dates can follow, as GitHub's tokens have them, once people ask.
4. **An `http://` origin on a public host.** Recommended: a warning at start. The other way refuses to start, which is safer and breaks reaching a server through an SSH tunnel at `localhost`.
5. **Who sees the audit log.** Recommended: every role, since reading what happened is part of looking after a system. The other way keeps it to admins.
