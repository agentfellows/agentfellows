# RFC 0024: A project's settings as one document

**Status:** Accepted, 2026-11-08, every open question as recommended; steps 1 to 3 built. Builds on [RFC 0001](0001-server-and-api.md) (the project, profiles, the catalog, the guardrail policy), [RFC 0004](0004-escalation-policies.md) (escalation), [RFC 0006](0006-wake-hours-caps-and-schedules.md) (wake settings), [RFC 0007](0007-an-applications-notices.md) (each person's quiet hours and digest), [RFC 0009](0009-connections-application-calls-and-provider-keys.md) (connections and application calls) and [RFC 0011](0011-deciding-with-or-without-a-passkey.md) (deciding with or without a passkey).

## Summary

A project's settings are spread over a dozen routes: wake hours and caps, escalation limits and policies, the guardrail policy, the memory budget, the compute tiers and provider profiles, each connection's settings, limits and application actions, which tools need a passkey to decide, and each person's quiet hours and digest. An application that wants to move a project to another machine, keep its settings in a repository, or go back to how they were last week must read each route and write each back in the right order, and nothing tells it what a write would change before it happens.

This RFC gives the project's settings as one document: `GET /v1/settings` reads them all, and `PUT /v1/settings` takes a document back, first as a dry run that says what would change, section by section, then applied in one transaction with a passkey. Keys and secrets are never in it; the document names the ones a section needs, so the application can ask for them after.

## What it must do

- **Hold no secret.** No key, token, password, webhook secret or sign-in. A section that needs one names it, such as `github_token` for the `github` connection, and says whether the project has it.
- **Hold no history or people.** No runs, memory records, files, proposals, audit chain, organisation, agents, people or sessions. Settings only.
- **Say before it changes.** A dry run answers every change, before and after, so a person decides with the whole picture.
- **Change all or nothing.** The chosen sections are applied in one transaction, recorded once.
- **Never lower a decision quietly.** A document that lets a tool be decided without a passkey, or points a key at another server (`sends_key` settings), is applied only with the person's passkey, as RFC 0011 requires for lowering a tool by hand.
- **Read old documents, refuse new ones.** A document from a newer server is refused with the version it needs.

## The document

```json
{
  "agentfellows_settings": 1,
  "exported_at": "2026-11-08T21:40:00Z",
  "server": "0a5085a",
  "sections": {
    "wake": { "on": true, "time_zone": "Europe/London", "from": "08:00", "to": "20:00",
              "days": [1, 2, 3, 4, 5], "cap_usd": 1, "weekly_cap_usd": 5 },
    "escalation": { "limits": { ... }, "policies": [ ... ] },
    "policy": { ... },
    "memory": { "tokens": 600 },
    "models": { "profiles": [ { "id": "...", "name": "Local (Ollama)", "kind": "compatible",
                                "service_url": "http://127.0.0.1:7171", "key_env": "AW_LOCAL_KEY" } ],
                "tiers": [ { "tier": "T3", "profile": "...", "model": "deepseek-v4-pro" } ] },
    "connections": [
      { "name": "github", "connector": "github",
        "settings": { "repo": "desk/work", "api": "https://api.github.com" },
        "limits": { "per_minute": 60, "per_day": 5000 },
        "application_actions": ["github.issues", "github.comment"],
        "needs": [ { "secret": "github_token", "set": true } ] }
    ],
    "decide_with": [ { "tool": "bluesky.post", "with": "passkey" } ],
    "you": { "quiet_from": "23:00", "quiet_to": "07:00", "digest_at": "08:00" }
  }
}
```

Each section is what its own route reads today, so the document grows with the routes and a section is replaced the way its route replaces it. `you` is the settings of the person reading, and is applied to the person writing; another person's are never in it.

Sign-in apps (RFC 0016) are left out: an own app's client secret is a secret, and the built-in app is the server's.

## Reading

`GET /v1/settings`, the scope `settings:read`, which a key holding every `*:read` scope of the sections also passes. A key reads every section but `you`, which needs a person's session. Reading is recorded as `settings.read`, so an application exporting a project's settings shows in its chain.

## Writing

```
PUT /v1/settings?dry_run=true      the document, from a person's session
→ 200 { "sections": [ { "name": "wake", "changes": [
          { "path": "/from", "before": "08:00", "after": "09:00" } ] }, ... ],
        "needs_passkey": true,
        "needs": [ { "connection": "github", "secret": "github_token", "set": false } ],
        "unknown": ["a_section_from_later"] }
```

The dry run changes nothing. It answers each section that would change with its changes as JSON pointers, the secrets the project lacks for what the document sets up, the sections it does not know (kept out, never an error, so a newer application's extras do not stop an import), and whether applying takes the passkey.

```
POST /v1/settings/start    { "document": {...}, "sections": ["wake", "connections"] }
→ the passkey request, signed over the digest of the document and the sections chosen
POST /v1/settings/finish   { "ceremony": "...", "credential": {...} }
→ 200 { "applied": ["wake", "connections"], "digest": "sha256:..." }
```

Applying is always a passkey ceremony, from a person's session: a document can carry anything a person could set by hand, lowering a decision included, and one rule is simpler to trust than a rule that depends on what is inside. The sections chosen are applied in one transaction, recorded as `settings.imported` with the sections, the document's digest and its `exported_at`, never its contents.

A connection in the document that the project lacks is added (`connection.added`), its keys left for a person to give. A connection the project has and the document lacks is kept: an import adds and changes, never removes. An application action is listed only if the action exists and needs no approval, as `PUT .../application-actions` checks today.

## For an application

The Rust client and the TypeScript SDK gain `settings()`, `settingsDryRun(document)`, and `importSettings(document, sections)`, the last two with the passkey ceremony as `decideWith` has. An application that keeps settings of its own puts the server's document inside its own file, so one file moves a whole setup.

## Steps

1. **Reading:** `GET /v1/settings` with every section, `settings.read`. Check: the document holds every setting the routes read, and no secret, by a test that sets every key and searches the document for each value.
2. **The dry run.** Check: a document changed in one setting of each section answers exactly those changes, and an empty change answers none.
3. **Applying, with the passkey,** and the clients. Check: settings read from one project and applied to a new one read back the same, but for the keys, which are named as needed; a document lowering `bluesky.post` is refused without the passkey.

## Decided

Every open question was decided as recommended:

1. **`you` is in the document,** the reading person's only, so moving to another machine keeps a person's quiet hours; another person's never.
2. **Agents' own settings are not in it.** They belong with the organisation, which a later template document would carry without history.
3. **An import adds and changes, never removes,** so a partial document never deletes a connection. Removing stays a person's act on each.
4. **Applying is always a passkey ceremony,** whatever the document holds.
5. **The catalog is not in the first version:** a webhook tool's signing secret is a secret, and tools come with the agents that use them.

## As built

Lists are compared and merged by name: connections by `name`, profiles by `name`, tiers as `T0` to `T5`, tools by `tool`; a change inside one is at that name, such as `/github/limits/per_day`. An array that is a value, such as a policy's `rules` or a connection's `application_actions`, is answered whole at its own pointer, as it is replaced whole. The models section names profiles rather than their ids, and a tier names its profile, so a document moves to a project where the profile has another id. The dry run's `needs` lists only keys the document's project had and this one lacks, and its `skipped` the tools it decides that the catalog lacks. Profiles and tiers gained `create_in`, `change_in` and `set_in`, which take the caller's transaction, so the whole document is applied in one.
