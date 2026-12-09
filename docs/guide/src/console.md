# Console

The server has pages for your project's people at its own address, such as `http://localhost:7080`. People sign in with a passkey: the device's screen lock, or a security key.

![The Overview: what waits for a person, sentences for what stands out, charts of spend, runs, decisions and run time, then recent runs, budgets and the server's parts](images/console-overview.webp)

| Page | What it shows |
|---|---|
| Overview | What needs a person now: runs going, proposals waiting and open escalations. Then how it is going over the last 7 or 30 days: spend by agent, runs by outcome, decisions and how long they waited, and run time by agent, with a sentence for what stands out, such as an agent failing more than the week before, a budget nearly spent or approvals left waiting. Then recent runs, budgets and the server's parts |
| Runs | The runs, newest first, by state |
| A run | What the agent does as it happens: its text, its tool calls with their results, and its proposals. Its cost, its answer, and a button to stop it |
| Approvals | What waits for a person's decision, with the tool's arguments in full and a warning when the run had read outside content. Each is approved or declined with a passkey, or with the session when the tool allows it |
| Agents | Each agent's settings, instructions, runs and revisions. Pause or resume it, or give it a task to start a run |
| Tools | The tool catalog, and how each tool's calls are approved. Add a webhook tool, or change one; let any signed-in person decide a tool's calls, which asks for your passkey. Add an MCP server at an address and sign in to it, or a program on this machine, then switch its tools on or off |
| Connections | Each service the project reaches: give or check its keys, or sign in on the service's own page; switch its actions on for agents; set its settings, how many calls a run and a day may make, and which actions your applications may call. Add a second account of the same service under a name of its own |
| Files | The folders people and agents share. Make a folder, add a file or write a note; edit a text file and put back an earlier copy; move a file. Share a folder with an agent, a group or every agent, read, add, change or manage, and restrict it to its own shares. The first time, choose the folder connection the files are kept in |
| Memory | What agents remember. Write the notes every run is given and set how much memory a run gets. Read each agent's records, search them, mark one trusted or untrusted, share it with the agent's group or the whole project, or forget it; edit an agent's core notes and teach it something |
| Budgets | Spending limits for the project, an agent or person, a group or a label, a day, a week or a month, each with what it has spent so far. A spent budget stops new runs until its period ends. Limits on how many runs go at once, for the project, an agent or a provider profile |
| API keys | The keys applications use, for admins: each key's scopes, who made it, when it was last used and when it expires, keys unused for 90 days and keys expiring within 14 days first. Make a key with scopes chosen by area and an expiry, a year unless you choose otherwise; rotate one, which keeps the old key working until you revoke it; revoke one at once. A key is shown once, when it is made |
| Audit log | Every event of the project, newest first, searched by words, area, who and when. **Verify the chain** checks every event's hash from the first, so nothing was changed or taken out |
| People | Who is in the project and their access. Invite someone, change what they may do, remove someone who has left, and end your own sessions on other devices |

![Approvals: two proposals waiting, each with its tool's arguments in full and buttons to approve or decline, then the decisions made lately](images/console-approvals.webp)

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
