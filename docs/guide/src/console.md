# Console

The server has pages for your project's people at its own address, such as `http://localhost:7080`. People sign in with a passkey: the device's screen lock, or a security key. The console operates the system; the pages your own users work in belong to [your application](your-application.md).

![The Overview: what waits for a person, sentences for what stands out, charts of spend, runs, decisions and run time, then recent runs, budgets and the server's parts](images/console-overview.webp)

The menu groups the pages under four headings: **Operate**, for running the system day to day (Overview, Approvals, Runs, Escalations, Scheduled work, Notifications); **Maintain**, for what it is made of (Agents, Memory, Files, Tools, Skills, Connections, Models, Budgets); **Govern**, for who may act (People, API keys, Audit log, Events out); and **Server**, for the server itself (Health). A heading shows when your access opens one of its pages.

| Page | What it shows |
|---|---|
| Overview | What needs a person now: runs going, approvals waiting and open escalations. Then how it is going over the last 7 or 30 days: spend by agent, runs by outcome, decisions and how long they waited, and run time by agent, with a sentence for what stands out, such as an agent, a connection or a tool failing more than the week before, a budget nearly spent or approvals left waiting, decided only after a day or expiring undecided, or calls refused by a guardrail or a connection's limits more than before. Then recent runs, budgets and the server's parts |
| Runs | The runs, newest first, by state |
| A run | What the agent does as it happens: its text, its tool calls with their results, and its approvals. Its cost, its answer, and a button to stop it |
| Approvals | What waits for a person's decision, with the tool's arguments in full and a warning when the run had read outside content. Each is approved or declined with a passkey, or with the session when the tool allows it |
| Escalations | Stuck work, open ones first, with their count by Escalations in the menu: what is stuck and why, whose work it is, and where it stands in its policy. One opens on the steps it took, who was woken or told and who was passed over. An operator answers it, ends it with why, or marks it seen; each ends it. Below the list, the policies and the limits on the server's own kinds, which an admin changes |
| Scheduled work | What wakes agents later: schedules with their next time and time zone, timers soonest first, and waits with how each stands, then the latest wakes and how their shifts ended. A role that may change wakes sets or removes a schedule or timer and removes a wait; one that may send signals sends a wait's signal. A viewer reads them without their tasks |
| Notifications | What the server and your application told you, newest first, the unseen ones marked, with their count by Notifications in the menu, red when one is urgent. **Open** marks one seen and goes where it links, such as the audit log at an event; **Mark all seen** clears the count. An escalation's notification stays unseen until you mark it seen, which ends the escalation, so **Open** and **Mark all seen** leave it |
| Agents | Each agent's settings, instructions, runs and revisions. Pause or resume it, or give it a task to start a run |
| Tools | The tool catalog, and how each tool's calls are approved. Add a webhook tool, or change one; let any signed-in person decide a tool's calls, which asks for your passkey. Add an MCP server at an address, signed in to on its own page or with a key in a header, or a program on this machine, then switch its tools on or off. Give a server's key again when it refuses one |
| Skills | The skill library: each skill's version, source and the agents that name it, and the skills in the project's files the library does not hold. A skill's page shows its `SKILL.md`, its files and its versions. The Plugins tab lists the plugins, each with its skills, MCP servers and a scan of its files. An admin adds, changes, removes and moves skills, and installs, updates, trusts and removes plugins, each from a plan that shows what changes; see [Skills & plugins](skills.md) |
| Connections | Each service the project reaches: give or check its keys, or sign in on the service's own page; switch its actions on for agents; set its settings, how many calls a run and a day may make, and which actions your applications may call. Add a second account of the same service under a name of its own. Add [your own service](own-services.md) from its API description, and approve its versions |
| Files | The folders people and agents share. Make a folder, add a file or write a note; edit a text file and put back an earlier copy; move a file. Share a folder with an agent, a group or every agent, read, add, change or manage, and restrict it to its own shares. The first time, choose the folder connection the files are kept in |
| Memory | What agents remember. Write the notes every run is given and set how much memory a run gets. Read each agent's records, search them, mark one trusted or untrusted, share it with the agent's group or the whole project, or forget it; edit an agent's core notes and teach it something |
| Models | The provider profiles agents' runs go through: the service, the variable holding its key and the upstream provider, and what each compute tier from 0 to 5 runs on: its model, profile, harness and whether it thinks. An admin adds or changes a profile and sets or clears a tier. The key is held by the service and named here by its variable |
| Budgets | Spending limits for the project, an agent or person, a group or a label, a day, a week or a month, each with what it has spent so far. A spent budget stops new runs until its period ends. Limits on how many runs go at once, for the project, an agent or a provider profile |
| API keys | The keys applications use, for admins: each key's scopes, who made it, when it was last used and when it expires, keys unused for 90 days and keys expiring within 14 days first. Make a key with scopes chosen by area and an expiry, a year unless you choose otherwise; rotate one, which keeps the old key working until you revoke it; revoke one at once. A key is shown once, when it is made |
| Audit log | Every event of the project, newest first, searched by words, area, who and when. **Verify the chain** checks every event's hash from the first, so nothing was changed or taken out |
| Events out | Where the project's audit events are delivered, in order and signed with the webhook secret, and how delivery stands: the last event taken, how many wait, and why the last batch was refused. An admin sets the address, the actions to deliver and where to start, stops delivery, or makes a new webhook secret, shown once. Webhook tools' calls are signed with the same secret, so a new one needs the application to use it at once. An address on the server's machine or a private network is refused until it is listed in [`FELLA_PRIVATE_ADDRESSES`](settings.md) |
| Health | Each part of the server, operational, down or not set up, checked every 15 seconds, and its counters since it started. Their history is kept by whatever scrapes them; see [health and metrics](health.md) |
| People | Who is in the project and their access. Invite someone, change what they may do, send someone a new sign-in link, and remove someone who has left |
| Your sign-in | From your name at the foot of the menu: your passkeys, with when each was last used; add one for another device or a new address, or remove one; how many recovery codes you have left, and new ones; your sessions, each ended from here |

![Approvals: two approvals waiting, each with its tool's arguments in full and buttons to approve or decline, then the decisions made lately](images/console-approvals.webp)

![An agent's page: a box to give it a task, its runs, and its settings, instructions and revisions](images/console-agent.webp)

## Stopping every agent

**Stop every agent**, at the foot of the menu on every page for operators and admins, stops every run going and refuses new ones until someone resumes them. It asks why, and needs no passkey, so it is quick when something goes wrong. Every person is told at once, and a banner on every page says who stopped them, when and why. **Resume them** on the banner asks for your passkey when you signed in more than 10 minutes ago; runs the stop ended are not started again. A paused group shows on the banner too.

## The first person

Invite yourself from the server's machine:

```sh
fella-server invite "Your name"
```

It prints a link to open once, within 24 hours:

```
Your name is invited to My desk. Open this link to join, once, by 2026-12-08 14:00 UTC:
http://localhost:7080/join#fi_...
```

You join as an admin. The page makes your passkey and shows ten recovery codes, once. Keep them: each signs you in once if you lose your passkey.

Then sign in at `/sign-in`. The browser offers the passkeys it holds for the address.

## More people

An admin invites others on the People page, each with their access. The page shows the link to send, `ORIGIN/join#INVITE`, once. Steps that change who may act, such as inviting, changing access and removing, ask for your passkey again when you signed in more than 10 minutes ago.

## When someone cannot sign in

A person who still has a recovery code signs in with it, under **Lost your passkey?**, then adds a passkey on **Your sign-in**.

Otherwise an admin sends them a new sign-in link: **Sign-in link** on their row of the People page. They make a passkey with it and stay the same person, with their history, access and notifications. The admin chooses what happens to their old passkeys:

- **Remove them,** when a device was lost or stolen: their passkeys, recovery codes and sessions stop working at once. They get new recovery codes with the new passkey.
- **Keep them,** when the console moved to a new address: their passkeys still work where they were made.

The link works once, within 24 hours, and opens at `FELLA_ORIGIN` whatever address the admin is at. When nobody can sign in, make it on the server's machine, naming the person or their id:

```sh
fella-server sign-in-link "Your name" --remove
```

Every admin is told at once, on the Notifications page, of a sign-in link, a change of access, a removed person and a key that can change who may act; see [changes to access](notifications.md#changes-to-access).

## Choosing the console's address

Browsers make passkeys only at `https://` with a domain name, or at `localhost`: not at `http://` on another host, and not at an IP address. `fella-server serve` warns at start when `FELLA_ORIGIN` is one of those, and starts anyway, for tests and SSH tunnels to `localhost`.

Choose the address before you invite anyone, since a passkey belongs to its domain:

- An `https://` address with a domain, such as `https://agents.example.com`, with TLS at a proxy in front of the server.
- `FELLA_PASSKEY_DOMAIN` set to the parent domain, `example.com`, so a later move to another name under it, such as `https://ops.example.com`, keeps every passkey working.
- If the domain changes after all, each person needs a new sign-in link that keeps their passkeys: an admin makes them on the People page at the new address, signed in with a recovery code or a link from `fella-server sign-in-link`.

When the sign-in page is at the wrong address for a passkey, it says which address it is at and to open the one the admin gave.

## Access

Each person has one of three kinds of access. The server checks it on every request, so a page and the API refuse the same things.

| Access | May |
|---|---|
| Admin | Everything: people and their access, API keys, tools, connections, budgets and agents' settings |
| Operator | Read everything. Stop every agent and resume them, start and stop runs, decide approvals, answer escalations, work with files and correct memory |
| Viewer | Read how the system stands: runs' state and cost, approvals, agents, setup and the audit log. Not files, memory, or what runs were asked and answered, which may hold what customers wrote. Decide nothing |

People who joined before access existed are admins. A project always keeps one admin: the last one cannot be removed or given other access. `GET /v1/me` answers your access and what it allows.

Access is apart from the roles on the organisation's chart, which say what a member does there and what an agent in it starts with.

## Passkeys at two addresses

A passkey belongs to a domain. To use the same passkeys on the console and on your application's own pages at another address, list the other address and name a domain both share:

```sh
FELLA_ORIGIN=https://agents.example.com
FELLA_PASSKEY_ORIGINS=https://app.example.com
FELLA_PASSKEY_DOMAIN=example.com
```

Set them before people make passkeys: a passkey made under one domain does not work under another.

## Turning it off

`FELLA_CONSOLE=off` stops serving the pages. The API is unchanged.
