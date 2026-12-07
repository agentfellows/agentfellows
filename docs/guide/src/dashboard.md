# Dashboard

The server has pages for your project's people at its own address, such as `http://localhost:7080`. People sign in with a passkey: the device's screen lock, or a security key.

| Page | What it shows |
|---|---|
| Overview | What needs a person now: runs going, proposals waiting and open escalations. Then recent runs, budgets and the server's parts |
| Runs | The runs, newest first, by state |
| A run | What the agent does as it happens: its text, its tool calls with their results, and its proposals. Its cost, its answer, and a button to stop it |
| Approvals | What waits for a person's decision, with the tool's arguments in full and a warning when the run had read outside content. Each is approved or declined with a passkey, or with the session when the tool allows it |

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

A signed-in person invites others through the API, `POST /v1/people`, and sends each their link, `ORIGIN/join#INVITE`.

## Passkeys at two addresses

A passkey belongs to a domain. To use the same passkeys on the dashboard and on your application's own pages at another address, list the other address and name a domain both share:

```sh
FELLA_ORIGIN=https://agents.example.com
FELLA_PASSKEY_ORIGINS=https://app.example.com
FELLA_PASSKEY_DOMAIN=example.com
```

Set them before people make passkeys: a passkey made under one domain does not work under another.

## Turning it off

`FELLA_DASHBOARD=off` stops serving the pages. The API is unchanged.
