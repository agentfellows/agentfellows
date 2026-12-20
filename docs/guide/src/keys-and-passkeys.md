# Manage keys and sign-ins

Two kinds of callers use the API. Applications authenticate with API keys, and people sign in with passkeys (sign-ins that use a device's fingerprint, face or PIN). This page shows how to make and rotate keys, invite people, and keep their sign-ins safe.

## Before you start

You'll need the [SDK](sdk.md)'s client, `fella`, with your application's key, and a page of your own where people can make a passkey. Passkeys need a host name, such as `localhost`, and `FELLA_ORIGIN` sets where your pages are served.

## Make an API key

A key can do whatever its scopes allow, and nothing more:

```ts
const key = await orThrow(
  fella.POST("/v1/keys", {
    body: {
      name: "Deploy pipeline",
      scopes: ["signals:send"],
      expires_at: "2027-12-31T00:00:00Z",
    },
  }),
);
```

```python
key = fella.create_key(
    name="Deploy pipeline",
    scopes=["signals:send"],
    expires_at="2027-12-31T00:00:00Z",
)
```

A few things to know about keys:

- **The secret is shown once.** The answer holds it, and this is the only time it is shown, so store it somewhere safe.
- **Scopes only narrow.** A key can create a new key with only the scopes it has itself. The [API reference](api/access-control.md) lists the scopes each operation needs.
- **Expiry is optional.** After `expires_at`, a request with the key is turned away with `key_expired`.
- **Each key is traced.** `GET /v1/keys` says who made each key (`made_by`) and when it was last used (`last_used_at`, to the minute).

## Rotate or revoke a key

`POST /v1/keys/{id}/rotate` makes a new key with the same name, scopes and length of life, and answers with its secret once. The old key is marked `replaced_by` the new one and keeps working until you revoke it, so an application can switch keys without stopping.

`DELETE /v1/keys/{id}` revokes a key at once.

## Invite the first person

Your application's key can invite the first person:

```ts
const invited = await orThrow(fella.POST("/v1/people", { body: { name: "Editor" } }));
```

```python
invited = fella.invite_person(name="Editor")
```

The person opens your page with the invite and makes a passkey there, in three steps:

1. Your backend sends the invite to `POST /v1/passkeys/register/start`, and passes the `options` from the answer to the page.
2. The page makes the passkey:

   ```ts
   import { createPasskey } from "@agentfellows/sdk/passkeys";

   const credential = await createPasskey(options);
   ```

3. Your backend sends the `credential`, with the first answer's `ceremony`, to `POST /v1/passkeys/register/finish`.

The answer holds the person's session and ten recovery codes. Show the codes once, so the person can keep them safe.

From then on, people can invite each other.

## Send a new sign-in link

When someone loses a device or moves to a new address, an admin who is signed in with a passkey can call `POST /v1/people/{id}/sign-in-link`. It answers with an invite for someone already in the project, along with the whole `link` at the server's `FELLA_ORIGIN`. The person registers a passkey through the same `register/start` and `register/finish`, and stays the same person.

`remove_old` chooses what happens to their old sign-ins:

| `remove_old` | What happens | Suits |
|---|---|---|
| `true` | Their passkeys, recovery codes and sessions stop working at once | A lost device |
| `false` | Their passkeys are kept, and the answer has no new recovery codes | An address that has moved |

A person can remove one of their own passkeys with `DELETE /v1/passkeys/{id}`, as long as it isn't their last. `GET /v1/passkeys` also answers with `recovery_codes_left`.

## How sessions work

- A session lasts 12 hours from its last use, and at most 7 days.
- Adding a way to sign in, or removing a person, needs a sign-in from the last 10 minutes.
- `POST /v1/sessions` makes a session for a person's device, such as a menu bar app. That session can work with agents, and it can't change settings.
- `DELETE /v1/people/{id}` removes a person who has left, and their sessions, passkeys and recovery codes stop working at once.

## Next steps

- Ask a person to [approve](approvals.md) sensitive actions with their passkey.
- Give people roles and teams with [People & teams](people-and-teams.md).

Reference: [Access control API](api/access-control.md).
