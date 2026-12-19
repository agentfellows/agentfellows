# Access control

Applications authenticate with API keys, and people sign in with passkeys (sign-ins that use a device's fingerprint, face or PIN).

The examples use the [SDK](sdk.md)'s client, `fella`.

## API keys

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

The answer holds the secret, and this is the only time it is shown, so store it somewhere safe. A key can create a new key with only the scopes it has itself. `expires_at` is optional: after that time, a request with the key is turned away with `key_expired`. Each key in `GET /v1/keys` says who made it (`made_by`) and when it was last used (`last_used_at`, to the minute).

`POST /v1/keys/{id}/rotate` makes a new key with the same name, scopes and length of life, and answers with its secret once. The old key is marked `replaced_by` the new one and keeps working until you revoke it, so an application can switch keys without stopping.

`DELETE /v1/keys/{id}` revokes a key at once. The [API reference](api/access-control.md) lists the scopes each operation needs.

## Inviting the first person

Your application's key can invite the first person:

```ts
const invited = await orThrow(fella.POST("/v1/people", { body: { name: "Editor" } }));
```

```python
invited = fella.invite_person(name="Editor")
```

The person opens your page with the invite and makes a passkey there. The steps are:

1. Your backend sends the invite to `POST /v1/passkeys/register/start`, and passes the `options` from the answer to the page.
2. The page makes the passkey:

   ```ts
   import { createPasskey } from "@agentfellows/sdk/passkeys";

   const credential = await createPasskey(options);
   ```

3. Your backend sends the `credential`, with the first answer's `ceremony`, to `POST /v1/passkeys/register/finish`.

The answer holds the person's session and ten recovery codes. Show the codes once, so the person can keep them safe.

From then on, people can invite each other.

## A new sign-in link

An admin who is signed in with a passkey can call `POST /v1/people/{id}/sign-in-link`. It answers with an invite for someone already in the project, along with the whole `link` at the server's `FELLA_ORIGIN`. The person registers a passkey through the same `register/start` and `register/finish`, and stays the same person. With `remove_old: true`, their passkeys, recovery codes and sessions stop working at once, which suits a lost device. With `false`, their passkeys are kept, which suits an address that has moved, and the answer then has no new recovery codes.

A person can remove one of their own passkeys with `DELETE /v1/passkeys/{id}`, as long as it is not their last. `GET /v1/passkeys` also answers with `recovery_codes_left`.

## Sessions

- A session lasts 12 hours from its last use, and at most 7 days.
- Adding a way to sign in, or removing a person, needs a sign-in from the last 10 minutes.
- `POST /v1/sessions` makes a session for a person's device, such as a menu bar app. That session can work with agents, and it can't change settings.
- `DELETE /v1/people/{id}` removes a person who has left, and their sessions, passkeys and recovery codes stop working at once.

Passkeys need a host name, such as `localhost`, and `FELLA_ORIGIN` sets where your pages are served.

Reference: [Access control API](api/access-control.md).
