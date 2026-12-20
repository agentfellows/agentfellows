# Console

The server has pages for your project's people at its own address, such as `http://localhost:7080`. People sign in with a passkey, which can be the device's screen lock or a security key. The console is for operating the system. The pages your own users work in belong to [your application](your-application.md).

![The Overview: what waits for a person, sentences for what stands out, charts of spend, runs, decisions and run time, then recent runs, budgets and the server's parts](images/console-overview.webp)

The menu groups the pages under four headings. **Operate** is for running the system day to day (Overview, Approvals, Runs, Escalations, Scheduled work, Notifications). **Maintain** is for what the system is made of (Agents, Memory, Files, Tools, Skills, Connections, Models, Budgets). **Govern** is for who can act (People, API keys, Audit log, Events out). **Server** is for the server itself (Health). A heading appears when your access opens one of its pages.

| Page | What it shows |
|---|---|
| Overview | What needs a person now: runs going, approvals waiting and open escalations. Below that, how things went over the last 7 or 30 days: spend by agent, runs by outcome, decisions and how long they waited, and run time by agent. A short sentence points out what stands out, such as an agent, a connection or a tool failing more than the week before, a budget nearly spent, approvals left waiting for a day or expiring undecided, or calls turned away by a guardrail or a connection's limits more often than before. Recent runs, budgets and the server's parts follow |
| Runs | The runs, newest first, grouped by state |
| A run | What the agent does as it happens: its text, its tool calls with their results, and its approvals. You also see its cost and its answer, and a button to stop it |
| Approvals | What waits for a person's decision, with the tool's arguments in full and a warning when the run had read outside content. Each one is approved or declined with a passkey, or with the session when the tool allows it |
| Escalations | Stuck work, open items first, with their count beside Escalations in the menu. Each shows what is stuck and why, whose work it is, and where it stands in its policy. Opening one shows the steps it took, who was woken or told, and who was passed over. An operator can answer it, end it with a reason, or mark it seen, and each of these ends it. Below the list are the policies and the limits on the server's own kinds, which an admin can change |
| Scheduled work | What wakes agents later: schedules with their next time and time zone, timers with the soonest first, and waits with how each one stands. Below them are the latest wakes and how their shifts ended. A role that can change wakes can set or remove a schedule or timer and remove a wait, and one that can send signals can send a wait's signal. A viewer reads all of this without the tasks |
| Notifications | What the server and your application told you, newest first, with the unseen ones marked. Their count appears beside Notifications in the menu, in red when one is urgent. **Open** marks one seen and goes where it links, such as the audit log at an event, and **Mark all seen** clears the count. An escalation's notification stays unseen until you mark it seen, which ends the escalation, so **Open** and **Mark all seen** leave it alone |
| Agents | Each agent's settings, instructions, runs and revisions. You can pause or resume an agent, or give it a task to start a run |
| Tools | The tool catalog, and how each tool's calls are approved. You can add a webhook tool or change one, and let any signed-in person decide a tool's calls, which asks for your passkey. You can add an MCP server at an address, signed in to on its own page or with a key in a header, or add a program on this machine, and then switch its tools on or off. When a server turns a key away, you can give it the key again |
| Skills | The skill library: each skill's version, source and the agents that name it, plus the skills in the project's files that the library doesn't hold yet. A skill's page shows its `SKILL.md`, its files and its versions. The Plugins tab lists the plugins, each with its skills, MCP servers and a scan of its files. An admin can add, change, remove and move skills, and install, update, trust and remove plugins, each from a plan that shows what changes. [Skills & plugins](skills.md) has the details |
| Connections | Each service the project reaches. You can give or check its keys, or sign in on the service's own page, switch its actions on for agents, and set its settings, how many calls a run and a day can make, and which actions your applications can call. You can add a second account of the same service under a name of its own, add [your own service](own-services.md) from its API description, and approve its versions |
| Files | The folders that people and agents share. You can make a folder, add a file or write a note, edit a text file and put back an earlier copy, and move a file. You can share a folder with an agent, a group or every agent, with read, add, change or manage rights, and restrict it to its own shares. The first time, you choose the folder connection the files are kept in |
| Memory | What agents remember. You can write the notes every run is given and set how much memory a run gets. You can read each agent's records, search them, mark one trusted or untrusted, share it with the agent's group or the whole project, or forget it, and you can edit an agent's core notes and teach it something |
| Models | The provider profiles that agents' runs go through, with the service, the variable holding its key and the upstream provider. It also shows what each compute tier from 0 to 5 runs on: its model, profile, harness and whether it thinks. An admin can add or change a profile and set or clear a tier. The service holds the key, and this page names it by its variable |
| Budgets | Spending limits for the project, an agent or person, a group or a label, for a day, a week or a month, each with what it has spent so far. When a budget is spent, new runs wait until its period ends. The page also sets limits on how many runs go at once, for the project, an agent or a provider profile |
| API keys | The keys that applications use, visible to admins. Each key shows its scopes, who made it, when it was last used and when it expires, with keys unused for 90 days and keys expiring within 14 days listed first. You can make a key with scopes chosen by area and an expiry, which is a year unless you choose otherwise. You can rotate a key, which keeps the old key working until you revoke it, or revoke one at once. A key is shown once, when it is made |
| Audit log | Every event of the project, newest first, which you can search by words, area, who and when. **Verify the chain** checks every event's hash from the first, so you can be sure nothing was changed or taken out |
| Events out | Where the project's audit events are delivered, in order and signed with the webhook secret, and how delivery stands: the last event taken, how many wait, and why the last batch was turned away. An admin can set the address, the actions to deliver and where to start, stop delivery, or make a new webhook secret, which is shown once. Webhook tools' calls are signed with the same secret, so after a new one your application needs to use it at once. An address on the server's machine or a private network isn't accepted until it is listed in [`FELLA_PRIVATE_ADDRESSES`](settings.md) |
| Health | Each part of the server, shown as operational, down or not set up, checked every 15 seconds, along with its counters since it started. Whatever scrapes the counters keeps their history, and [health and metrics](health.md) explains how |
| People | Who is in the project and their access. You can invite someone, change what they can do, send someone a new sign-in link, and remove someone who has left |
| Your sign-in | Reached from your name at the foot of the menu. It shows your passkeys and when each was last used, and lets you add one for another device or a new address, or remove one. It also shows how many recovery codes you have left and lets you make new ones, and it lists your sessions, each of which you can end from here |

![Approvals: two approvals waiting, each with its tool's arguments in full and buttons to approve or decline, then the decisions made lately](images/console-approvals.webp)

![An agent's page: a box to give it a task, its runs, and its settings, instructions and revisions](images/console-agent.webp)

## Stopping every agent

**Stop every agent** sits at the foot of the menu on every page for operators and admins. It stops every run that is going and turns new ones away until someone resumes them. It asks why and needs no passkey, so it is quick when something goes wrong. Every person is told at once, and a banner on every page says who stopped the agents, when and why. **Resume them** on the banner asks for your passkey if you signed in more than 10 minutes ago. Runs that the stop ended are not started again. A paused group shows on the banner too.

## The first person

You can invite yourself from the server's machine:

```sh
fella-server invite "Your name"
```

It prints a link that opens once, within 24 hours:

```
Your name is invited to My desk. Open this link to join, once, by 2026-12-08 14:00 UTC:
http://localhost:7080/join#fi_...
```

You join as an admin. The page makes your passkey and shows ten recovery codes, once, so please keep them somewhere safe. Each code signs you in one time if you lose your passkey.

After that, you sign in at `/sign-in`, where the browser offers the passkeys it holds for the address.

## More people

An admin invites others on the People page, giving each person their access. The page shows the link to send, `ORIGIN/join#INVITE`, once. Steps that change who can act, such as inviting, changing access and removing, ask for your passkey again if you signed in more than 10 minutes ago.

## When someone can't sign in

A person who still has a recovery code can sign in with it, under **Lost your passkey?**, and then add a passkey on **Your sign-in**.

Otherwise an admin can send them a new sign-in link with **Sign-in link** on their row of the People page. They make a passkey with it and stay the same person, with their history, access and notifications. The admin chooses what happens to their old passkeys:

- **Remove them,** when a device was lost or stolen. Their passkeys, recovery codes and sessions stop working at once, and they get new recovery codes with the new passkey.
- **Keep them,** when the console moved to a new address. Their passkeys still work where they were made.

The link works once, within 24 hours, and opens at `FELLA_ORIGIN` whatever address the admin is at. When nobody can sign in, you can make the link on the server's machine, naming the person or their id:

```sh
fella-server sign-in-link "Your name" --remove
```

Every admin is told at once, on the Notifications page, about a sign-in link, a change of access, a removed person and a key that can change who can act. [Changes to access](notifications.md#how-admins-hear-about-changes-to-access) has the details.

## Choosing the console's address

Browsers make passkeys at `https://` with a domain name, or at `localhost`. They don't make them at `http://` on another host, or at an IP address. When `FELLA_ORIGIN` is one of those, `fella-server serve` warns at start and runs anyway, which suits tests and SSH tunnels to `localhost`.

It helps to choose the address before you invite anyone, since a passkey belongs to its domain:

- An `https://` address with a domain, such as `https://agents.example.com`, with TLS at a proxy in front of the server.
- `FELLA_PASSKEY_DOMAIN` set to the parent domain, `example.com`, so that a later move to another name under it, such as `https://ops.example.com`, keeps every passkey working.
- If the domain does change, each person needs a new sign-in link that keeps their passkeys. An admin makes these on the People page at the new address, signed in with a recovery code or a link from `fella-server sign-in-link`.

When the sign-in page is at the wrong address for a passkey, it says which address it is at and asks you to open the one the admin gave.

## Access

Each person has one of three kinds of access. The server checks it on every request, so the console and the API allow and turn away the same things.

| Access | Can |
|---|---|
| Admin | Do everything: manage people and their access, API keys, tools, connections, budgets and agents' settings |
| Operator | Read everything. Stop every agent and resume them, start and stop runs, decide approvals, answer escalations, work with files and correct memory |
| Viewer | Read how the system stands: runs' state and cost, approvals, agents, setup and the audit log. Files, memory, and what runs were asked and answered stay out of view, because they may hold what customers wrote. A viewer decides nothing |

People who joined before access existed are admins. A project always keeps one admin, so the last one can't be removed or given other access. `GET /v1/me` answers with your access and what it allows.

Access is separate from the roles on the organisation's chart, which say what a member does there and what an agent in it starts with.

## Passkeys at two addresses

A passkey belongs to a domain. To use the same passkeys on the console and on your application's own pages at another address, list the other address and name a domain that both share:

```sh
FELLA_ORIGIN=https://agents.example.com
FELLA_PASSKEY_ORIGINS=https://app.example.com
FELLA_PASSKEY_DOMAIN=example.com
```

Set these before people make passkeys, because a passkey made under one domain doesn't work under another.

## Turning it off

`FELLA_CONSOLE=off` stops the server from serving the pages, and the API stays the same.
