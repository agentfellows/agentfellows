# Access control

Applications use API keys. People sign in with passkeys.

The examples use the [SDK](sdk.md)'s client, `fella`.

## API keys

A key does only what its scopes allow:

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

The answer holds the secret, and is the only time it is shown. A key can give a new key only the scopes it has. `expires_at` is optional: past it, a request with the key is refused with `key_expired`. Each key in `GET /v1/keys` says who made it (`made_by`) and when it was last used (`last_used_at`, to the minute).

`POST /v1/keys/{id}/rotate` makes a new key with the same name, scopes and length of life, and answers its secret once. The old key is marked `replaced_by` the new one and keeps working until you revoke it, so an application changes keys without stopping.

`DELETE /v1/keys/{id}` revokes a key at once. The [API reference](api/access-control.md) lists the scopes each operation needs.

## Invite the first person

Your application's key invites the first person:

```ts
const invited = await orThrow(fella.POST("/v1/people", { body: { name: "Editor" } }));
```

```python
invited = fella.invite_person(name="Editor")
```

They open your page with the invite and make a passkey there:

1. Your backend sends the invite to `POST /v1/passkeys/register/start`, and gives the answer's `options` to the page.
2. The page makes the passkey:

   ```ts
   import { createPasskey } from "@agentfellows/sdk/passkeys";

   const credential = await createPasskey(options);
   ```

3. Your backend sends the `credential`, with the first answer's `ceremony`, to `POST /v1/passkeys/register/finish`.

The answer holds the person's session and ten recovery codes. Show the codes once, for them to keep.

After that, people invite each other.

## A new sign-in link

`POST /v1/people/{id}/sign-in-link`, by an admin signed in with a passkey, answers an invite for someone already in the project, and the whole `link` at the server's `FELLA_ORIGIN`. It registers a passkey through the same `register/start` and `register/finish`, and the person stays the same person. `remove_old: true` stops their passkeys, recovery codes and sessions at once, after a lost device; `false` keeps their passkeys, after the address moved, and the answer then has no new recovery codes.

A person removes one of their own passkeys with `DELETE /v1/passkeys/{id}`, never their last. `GET /v1/passkeys` also answers `recovery_codes_left`.

## Sessions

- A session lasts 12 hours from its last use, and at most 7 days.
- Adding a way to sign in, or removing a person, needs a sign-in from the last 10 minutes.
- `POST /v1/sessions` makes a session for a person's device, such as a menu bar app. It can work with agents and cannot change settings.
- `DELETE /v1/people/{id}` removes a person who has left. Their sessions, passkeys and recovery codes stop working at once.

Passkeys need a host name, such as `localhost`. `FELLA_ORIGIN` sets where your pages are served.

Reference: [Access control API](api/access-control.md).
