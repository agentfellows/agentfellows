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
| Audit log | Every event of the project, newest first, searched by words, area, who and when. **Verify the chain** checks every event's hash from the first, so nothing was changed or taken out |
| People | Who is in the project. Invite someone, remove someone who has left, and end your own sessions on other devices |

![Approvals: two proposals waiting, each with its tool's arguments in full and buttons to approve or decline, then the decisions made lately](images/console-approvals.webp)

![An agent's page: a box to give it a task, its runs, and its settings, instructions and revisions](images/console-agent.webp)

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

The page makes your passkey and shows ten recovery codes, once. Keep them: each signs you in once if you lose your passkey.

Then sign in at `/sign-in`. The browser offers the passkeys it holds for the address.

## More people

A signed-in person invites others on the People page. The page shows the link to send, `ORIGIN/join#INVITE`, once. Steps that change who may act, such as inviting and removing, ask for your passkey again when you signed in more than 10 minutes ago.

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
