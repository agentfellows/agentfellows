# Credential broker

Agents use outside services without seeing their keys. A person gives each key once. A separate program, the broker, keeps the keys and makes the calls.

The examples use two clients of the [SDK](sdk.md): `fella`, with your application's key, and `person`, with a signed-in person's session.

## Give a key

Only a signed-in person can give a key:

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

`POST /v1/connections/{name}/secrets/{secret}/check` tries the key against its service.

For Google's services, a person signs in with their Google account. `POST /v1/connections/{name}/sign-in` answers the page to open.

## Let agents use it

Add the service's action to the tool catalog, then name it in an agent's `tools`:

```ts
await orThrow(fella.POST("/v1/tools", { body: { name: "web.search", kind: "connector" } }));
```

```python
fella.add_tool(name="web.search", kind="connector")
```

Each run gets a grant for the keys its tools need. The grant ends with the run.

## Services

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

`GET /v1/connections` lists each one's actions and the keys it needs. For a second account with a service, add a connection with a name of its own.

To reach any other service, add it from its API description as [your own service](own-services.md), or add an [MCP server or a webhook](tools.md). To ask for a service in the catalogue, [request it](https://github.com/agentfellows/agentfellows/issues/new?template=service-request.yml) on GitHub.

## Where keys are kept

`FELLA_SECRETS_STORE` sets the store:

| Value | Store |
|---|---|
| `file` | A file only you can read. The default |
| `keychain` | The macOS Keychain |
| `google` | Google Cloud Secret Manager |

Reference: [Credential broker API](api/keys.md).
