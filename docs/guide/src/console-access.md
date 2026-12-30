# Give people access

People sign in to the console with a passkey, which can be the device's screen lock or a security key. This page shows how to let the first person in, invite others, choose what each can do, and help someone who can't sign in.

## Before you start

Choose the console's address first, as [Choose the console's address](#choose-the-consoles-address) explains, because a passkey belongs to the address it was made at. For a system on your own computer, `localhost` works as it is.

## Invite the first person

You can invite yourself from the server's machine. On a system that `fella init` made, with the system running, do it in the system's folder:

```sh
fella invite "Your name"
```

Elsewhere, such as in Docker Compose or Kubernetes, run the server's own command where the server runs, with its settings:

```sh
fella-server invite "Your name"
```

Either prints a link that opens once, within 24 hours:

```
Your name is invited to My desk. Open this link to join, once, by 2026-12-08 14:00 UTC:
http://localhost:7080/join#fi_...
```

You join as an admin. The page makes your passkey and shows ten recovery codes, once, so please keep them somewhere safe. Each code signs you in one time if you lose your passkey.

After that, you sign in at `/sign-in`, where the browser offers the passkeys it holds for the address.

## Invite more people

An admin invites others on the People page, giving each person their access. The page shows the link to send, `ORIGIN/join#INVITE`, once. Steps that change who can act, such as inviting, changing access and removing, ask for your passkey again if you signed in more than 10 minutes ago.

## Choose what each person can do

Each person has one of three kinds of access. The server checks it on every request, so the console and the API allow and turn away the same things.

| Access | Can |
|---|---|
| Admin | Do everything: manage people and their access, API keys, tools, connections, budgets and agents' settings |
| Operator | Read everything. Stop every agent and resume them, start and stop runs, decide approvals, answer escalations, work with files and correct memory |
| Viewer | Read how the system stands: runs' state and cost, approvals, agents, setup and the audit log. Files, memory, and what runs were asked and answered stay out of view, because they may hold what customers wrote. A viewer decides nothing |

People who joined before access existed are admins. A project always keeps one admin, so the last one can't be removed or given other access. `GET /v1/me` answers with your access and what it allows.

Access is separate from the roles on the organisation's chart, which say what a member does there and what an agent in it starts with.

## Help someone who can't sign in

A person who still has a recovery code can sign in with it, under **Lost your passkey?**, and then add a passkey on **Your sign-in**.

Otherwise an admin can send them a new sign-in link with **Sign-in link** on their row of the People page. They make a passkey with it and stay the same person, with their history, access and notifications. The admin chooses what happens to their old passkeys:

- **Remove them,** when a device was lost or stolen. Their passkeys, recovery codes and sessions stop working at once, and they get new recovery codes with the new passkey.
- **Keep them,** when the console moved to a new address. Their passkeys still work where they were made.

The link works once, within 24 hours, and opens at `FELLA_ORIGIN` whatever address the admin is at. When nobody can sign in, you can make the link on the server's machine, naming the person or their id:

```sh
fella-server sign-in-link "Your name" --remove
```

Every admin is told at once, on the Notifications page, about a sign-in link, a change of access, a removed person and a key that can change who can act. [Changes to access](notifications.md#how-admins-hear-about-changes-to-access) has the details.

## Choose the console's address

Browsers make passkeys at `https://` with a domain name, or at `localhost`. They don't make them at `http://` on another host, or at an IP address. When `FELLA_ORIGIN` is one of those, `fella-server serve` warns at start and runs anyway, which suits tests and SSH tunnels to `localhost`.

It helps to choose the address before you invite anyone, since a passkey belongs to its domain:

- An `https://` address with a domain, such as `https://agents.example.com`, with TLS at a proxy in front of the server.
- `FELLA_PASSKEY_DOMAIN` set to the parent domain, `example.com`, so that a later move to another name under it, such as `https://ops.example.com`, keeps every passkey working.
- If the domain does change, each person needs a new sign-in link that keeps their passkeys. An admin makes these on the People page at the new address, signed in with a recovery code or a link from `fella-server sign-in-link`.

When the sign-in page is at the wrong address for a passkey, it says which address it is at and asks you to open the one the admin gave.

### Use passkeys at two addresses

A passkey belongs to a domain. To use the same passkeys on the console and on your application's own pages at another address, list the other address and name a domain that both share:

```sh
FELLA_ORIGIN=https://agents.example.com
FELLA_PASSKEY_ORIGINS=https://app.example.com
FELLA_PASSKEY_DOMAIN=example.com
```

Set these before people make passkeys, because a passkey made under one domain doesn't work under another.

## Next steps

- Make keys for your applications in [Manage keys and sign-ins](keys-and-passkeys.md).
- See who did what in the [audit trail](audit-log.md).
