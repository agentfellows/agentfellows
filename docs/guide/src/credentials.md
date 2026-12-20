# Connect outside services

The credential broker lets agents use outside services, such as web search, GitHub or Slack, without ever seeing their keys. A person gives each key once. A separate program, the broker, keeps the keys and makes the calls for the agents.

## Before you start

You'll need two clients of the [SDK](sdk.md): `fella`, with your application's key, and `person`, with a signed-in person's session. Only a signed-in person can give a key, which [Manage keys and sign-ins](keys-and-passkeys.md) explains.

## Give a key

A signed-in person gives a key, so these calls use the `person` client:

```ts
await orThrow(
  person.PUT("/v1/connections/{name}/secrets/{secret}", {
    params: { path: { name: "web", secret: "brave_search_api_key" } },
    body: { value: braveKey },
  }),
);
```

```python
person.put_connection_secret("web", "brave_search_api_key", value=brave_key)
```

`POST /v1/connections/{name}/secrets/{secret}/check` tries the key against its service, so you can confirm it works.

For Google's services, a person signs in with their Google account instead. `POST /v1/connections/{name}/sign-in` answers with the page to open.

## Let agents use the service

Add the service's action to the tool catalog, then name it in an agent's `tools`:

```ts
await orThrow(fella.POST("/v1/tools", { body: { name: "web.search", kind: "connector" } }));
```

```python
fella.add_tool(name="web.search", kind="connector")
```

Each run gets a grant for the keys its tools need, and the grant ends when the run does. The agent calls the tool, and the broker adds the key on the way out, so the key never enters the sandbox.

## The services you can connect

| Connection | What it does |
|---|---|
| `web` | Search the web and read pages |
| `github`, `linear`, `notion`, `asana` | Read and change issues, pages and tasks |
| `sentry` | Read errors, resolve and assign them |
| `slack` | Read and post in one channel |
| `intercom` | Read and answer customers' conversations |
| `hubspot` | Find, change and note contacts |
| `gmail`, `gmail_inbox`, `sendgrid` | Send and read email |
| `google_drive`, `google_sheets` | Work with documents and spreadsheets |
| `bluesky` | Search and post |
| `elevenlabs`, `fal` | Make speech and images |

`GET /v1/connections` lists each one's actions and the keys it needs. If you'd like a second account with a service, you can add a connection with a name of its own.

## Reach any other service

To reach a service that isn't in the list, you can add it from its API description as [your own service](own-services.md), or add an [MCP server or a webhook](tools.md). If you'd like a service added to the catalogue, you can [request it](https://github.com/agentfellows/agentfellows/issues/new?template=service-request.yml) on GitHub.

## Choose where keys are kept

`FELLA_SECRETS_STORE` chooses where the broker stores keys:

| Value | Store |
|---|---|
| `file` | A file that only you can read. This is the default |
| `keychain` | The macOS Keychain |
| `google` | Google Cloud Secret Manager |

## Next steps

- Require a person's [approval](approvals.md) before an agent's call sends anything out.
- Give agents tools of your own with [Tools & MCP](tools.md).

Reference: [Credential broker API](api/keys.md).
