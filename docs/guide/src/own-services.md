# Your own services

A service the built-in connections lack becomes a connection of your project from its OpenAPI description. Agents use it as any service: the broker keeps its key and sends it only to the hosts the connector lists.

The service is kept as two files, a connector and its provider:

- **The connector** lists the service's hosts and its actions. Each action has a request, a level (read, write or destructive) and recordings that replay its answers.
- **The provider** says how the key is sent: a bearer token, or a key in a header or in the query.

Each save is a new version. No agent uses a version until an admin approves it.

## Draft it

`fella connectors draft` writes both files from an OpenAPI 3 description: a JSON file, an `https://` address, or the service's domain. It needs no server:

```sh
fella connectors draft ./desk.json --name support_desk --only listTickets,sendReply
fella connectors draft stripe.com --only GetCustomers,GetCustomersCustomer
```

A domain is looked up in the [APIs.guru](https://apis.guru) directory of API descriptions. A domain with several APIs lists them, and `--api` names one, such as `googleapis.com --api tasks`. The connector file's header names where the description came from, and its licence when it gives one. `FELLA_APIS_GURU_URL` names another directory.

It writes `providers/support_desk.toml` and `connectors/support_desk.toml`, and lists what to check:

- **Levels** come from each operation's method: `GET` reads, `POST`, `PUT` and `PATCH` write, and `DELETE` is destructive.
- **Asks first** (`public`) is set on an action that is not a read when its words name sending, publishing, posting, email or a charge. Such an action waits for a person's approval each time.
- **Outside text** (`outside`) marks an action whose answers carry text written by others, such as a customer's message. The draft asks you to check each read.
- **Operations left out,** such as uploads, and why.

`--only` takes operation ids or tags. `--base` gives the service's address when the description has none, or not one at `https://`.

## From an Activepieces piece

[Activepieces](https://github.com/activepieces/activepieces) publishes hundreds of integrations, called pieces, under the MIT licence. A connector can run one in place of requests it describes:

```sh
fella connectors draft --piece @activepieces/piece-slack@0.24.4 --host slack.com
```

The draft comes from the metadata Activepieces publishes for the piece, and no code of the piece runs while drafting. `FELLA_PIECES_URL` names another place to read it from.

**What the draft takes from the piece:**
- **Its actions and their inputs,** from the piece's own fields. Files, and fields whose shape depends on another field's value, are left out, and the draft says so.
- **Levels** from the piece's own classification of each action.

**`--host` names the hosts the piece may reach.** When the broker runs the piece, its only way out is a proxy that reaches those hosts alone. When `--host` is missing, the draft names the hosts of the piece's sign-in as a hint.

**How it runs.** The broker installs the piece at its exact version, with npm's install scripts off. It runs each call in macOS's sandbox, holding a stand-in token in place of the key. The proxy puts the key in on the way to the service, so the key never enters the sandbox. A piece that signs in with OAuth 2 takes a token a person gives, for now. Pieces need Node on the broker's machine, and run on macOS only for now.

Add it with `fella connectors add --piece` and the same options; an admin approves it as any other.

## Try it with no account

`fella connectors stand-in` answers like the service from the same description, on this machine:

```sh
fella connectors stand-in ./desk.json --port 8790
```

It accepts any key and checks each request's shape. Set the connection's `api` setting to `http://127.0.0.1:8790` to call it.

## Add it

From the command line:

```sh
fella connectors add ./desk.json --name support_desk
fella connectors add --connector connectors/support_desk.toml --provider providers/support_desk.toml
```

The first drafts and saves in one step. The second saves files you edited.

In the console, **Connections**, **Add a service**: type the service's domain, or choose its description as a JSON file. The server drafts it and shows the actions, the hosts and what to check, and **Save it** saves it. For a domain, the server fetches the description from the directory only.

Every save is checked:

- both files parse, and the connector names its provider;
- each action describes its request;
- the connector's rules hold, such as `https://` hosts and a key sent only where the provider says;
- the recordings pass.

The name is lower case, such as `support_desk`, and cannot be a built-in connection's, an MCP server's or another connection's. Each file is at most 512 KB.

## Approve it

An admin approves a version in the console, on the service's page: **Approve version N**. Approving names the version's digest, the SHA-256 of its two files, so the version approved is the one read. It asks for your passkey when you signed in more than 10 minutes ago. An API key never approves.

Once approved, the project has a connection named as the service. Give its key, add its actions to the tool catalog and name them in an agent's `tools`, as for any [connection](credentials.md).

A service whose provider signs in on the service's own page, with OAuth 2, is refused at approval. It needs a key.

## Change it

Saving changed files makes the next version, which waits for an admin while the approved version stays in use:

```sh
fella connectors update support_desk --connector connectors/support_desk.toml --provider providers/support_desk.toml
fella connectors show support_desk
```

In the console, the service's page has **Change its files**. `show`, and the service's page, list what an admin reads before approving: the hosts, each action's level and marks, and what the draft said to check.

## Remove it

An admin removes a service from its page in the console. Every version goes, with the key of its connection, its settings and its tools. Removing is refused while other connections of the service remain.

## From the API

The examples use the [SDK](sdk.md)'s client, `fella`. Draft from a description and save the draft:

```ts
const draft = await orThrow(
  fella.POST("/v1/project-connectors/draft", { body: { domain: "desk.example", name: "support_desk" } }),
);
// Show draft.actions, draft.hosts and draft.notes to the person deciding.
await orThrow(
  fella.POST("/v1/project-connectors", {
    body: { connector: draft.connector, provider: draft.provider, notes: draft.notes },
  }),
);
```

```python
draft = fella.draft_project_connector(domain="desk.example", name="support_desk")
# Show draft["actions"], draft["hosts"] and draft["notes"] to the person deciding.
fella.add_project_connector(
    connector=draft["connector"], provider=draft["provider"], notes=draft["notes"]
)
```

`description` in place of `domain` sends a description you hold.

A key needs `connectors:write` to draft and save, and `connectors:read` to list and read. Approving and removing take an admin's session.

Reference: [Tools & MCP API](api/tools.md).
