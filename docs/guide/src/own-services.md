# Add your own services

When a service isn't among the built-in connections, you can add it to your project as a connection from its OpenAPI description. Agents use it like any other service: the broker keeps its key and sends it only to the hosts the connector lists.

The steps are: draft the connector, try it, save it, and have an admin approve it.

The service is stored as two files, a connector and its provider:

- **The connector** lists the service's hosts and its actions. Each action has a request, a level (read, write or destructive) and recordings that replay its answers.
- **The provider** says how the key is sent: as a bearer token, or as a key in a header or in the query.

Each save is a new version, and agents start using a version once an admin approves it.

## Before you start

You'll need the `fella` command line, installed as the [Quickstart](quickstart.md#1-install-it) shows, and the service's OpenAPI 3 description, or its domain. Saving needs a key with the scope `connectors:write`, and approving needs an admin.

## Draft a connector

`fella connectors draft` writes both files from an OpenAPI 3 description. The description can be a JSON file, an `https://` address, or the service's domain, and the command works without a server:

```sh
fella connectors draft ./desk.json --name support_desk \
  --only listTickets,sendReply
fella connectors draft stripe.com \
  --only GetCustomers,GetCustomersCustomer
```

A domain is looked up in the [APIs.guru](https://apis.guru) directory of API descriptions. When a domain has several APIs, the command lists them and `--api` picks one, such as `googleapis.com --api tasks`. The connector file's header says where the description came from, and gives its licence when it has one. `FELLA_APIS_GURU_URL` points to another directory.

It writes `providers/support_desk.toml` and `connectors/support_desk.toml`, and lists what is worth a look before you save:

- **Levels** come from each operation's method: `GET` is a read, `POST`, `PUT` and `PATCH` are writes, and `DELETE` is destructive.
- **Asks first** (`public`) is set on an action that isn't a read when its words mention sending, publishing, posting, email or a charge. Such an action waits for a person's approval each time.
- **Outside text** (`outside`) marks an action whose answers carry text written by others, such as a customer's message. The draft asks you to check each read.
- **Operations left out,** such as uploads, with the reason for each.

`--only` takes operation ids or tags. `--base` gives the service's address when the description has none, or has one that isn't at `https://`.

## Try it without an account

`fella connectors stand-in` answers like the service, using the same description, on your own machine:

```sh
fella connectors stand-in ./desk.json --port 8790
```

It accepts any key and checks the shape of each request. To call it, set the connection's `api` setting to `http://127.0.0.1:8790`.

## Save it

From the command line:

```sh
fella connectors add ./desk.json --name support_desk
fella connectors add \
  --connector connectors/support_desk.toml \
  --provider providers/support_desk.toml
```

The first command drafts and saves in one step. The second saves files you have edited.

In the console, open **Connections** and choose **Add a service**. Type the service's domain, or pick its description as a JSON file. The server drafts the connector and shows the actions, the hosts and what to check, and **Save it** saves it. For a domain, the server fetches the description from the directory only.

Every save is checked, so you know a saved version is sound:

- both files parse, and the connector names its provider;
- each action describes its request;
- the connector's rules hold, such as `https://` hosts and a key sent only where the provider says;
- the recordings pass.

The name is lower case, such as `support_desk`, and it needs to differ from every built-in connection, MCP server and other connection. Each file can be up to 512 KB.

## Approve it

An admin approves a version in the console, on the service's page, with **Approve version N**. Approving names the version's digest, the SHA-256 of its two files, so the version that gets approved is the one the admin read. If you signed in more than 10 minutes ago, the console asks for your passkey. Approvals are decided by people, so an API key can't approve a version.

Once a version is approved, the project has a connection named after the service. Give it a key, add its actions to the tool catalog and name them in an agent's `tools`, as for any [connection](credentials.md).

Approval needs a service that works with a key. A service whose provider signs in on the service's own page, with OAuth 2, is turned away at approval.

## Change it

Saving changed files makes the next version. It waits for an admin, and the approved version stays in use meanwhile:

```sh
fella connectors update support_desk \
  --connector connectors/support_desk.toml \
  --provider providers/support_desk.toml
fella connectors show support_desk
```

In the console, the service's page has **Change its files**. Both `show` and the service's page list what an admin reads before approving: the hosts, each action's level and marks, and what the draft said to check.

## Remove it

An admin removes a service from its page in the console. Every version goes, together with the key of its connection, its settings and its tools. To remove a service, first remove any other connections that use it. Removal isn't accepted while they remain.

## Do it from the API

The examples use the [SDK](sdk.md)'s client, `fella`. They draft a connector from a description and then save the draft:

```ts
const draft = await orThrow(
  fella.POST("/v1/project-connectors/draft", {
    body: { domain: "desk.example", name: "support_desk" },
  }),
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

If you already hold a description, send it as `description` in place of `domain`.

A key needs `connectors:write` to draft and save, and `connectors:read` to list and read. Approving and removing are done with an admin's session.

## Next steps

- Give the new connection a key and let agents use it, as [Connect outside services](credentials.md) shows.
- Make its writing actions wait for a person with [Require approval](approvals.md).

Reference: [Tools & MCP API](api/tools.md).
