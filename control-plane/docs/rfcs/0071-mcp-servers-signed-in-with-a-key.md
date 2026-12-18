# RFC 0071: MCP servers signed in with a key, or with none

**Status:** Accepted, 2026-12-18; steps 1 and 4 built; steps 2 and 3 wait until a project needs them. Builds on [RFC 0013](0013-connectors-as-data.md) step 4 (MCP servers as connections), [RFC 0016](0016-a-connections-upkeep.md) (a connection's upkeep), [RFC 0018](0018-mcp-servers-that-are-programs.md) (MCP servers that are programs) and [RFC 0053](0053-a-projects-plugins.md) (a project's plugins).

## In one paragraph

A remote MCP server becomes a connection today only when it signs people in through MCP's authorization: OAuth 2 found from the server's own metadata. Many servers take a key instead. A company's own server may take one in a header, a hosted server may put one in its address, and a server on a company's own network may take none. This RFC lets a person add such a server in three more ways. **A key in a header**, such as `Authorization: Bearer ...` or `X-API-Key`. **An address that holds a key**, such as a hosted server's personal address. **No sign-in**, for a server at an address the operator lists as private. In every case the broker holds the key, sends it to the server's own address alone, and keeps it out of answers, the database and the audit chain. The server's tools are what they are today: off until a person turns each on, with levels from their annotations, and taken off again when their descriptions change.

## Words used here

- **A remote MCP server** is one reached over MCP's Streamable HTTP at an address, as opposed to a program the broker starts (RFC 0018).
- **MCP's authorization** is the sign-in the MCP specification describes: the server's answer without a token names its protected resource's metadata (RFC 9728), which names an OAuth 2 authorization server.
- **The server's origin** is its address's scheme, host and port.
- **A private address** is one on the server's machine or a private network, such as `localhost` or `10.0.0.5`.

## Why

**Header keys are the common case.** The MCP specification makes authorization optional, and many servers do without OAuth:
- A company's internal server, built in an afternoon, usually checks a static key in a header.
- Hosted servers that gather many services under one address, such as those of integration platforms, usually hand each customer a key or a personal address.
- Plugins carry such servers too. RFC 0053 keeps the names of a remote server's headers that carry a secret, such as `Authorization` in a plugin's `.mcp.json`. Today a person can see such a server waiting and has no way to add it, since only OAuth is offered.

**A server on a company's own network may take no key at all.** It trusts the network it sits on. Today the broker reaches no private address, so such a server cannot be added.

Without these, a person who wants one of these servers would set it up in an agent's harness by hand, with the key where the agent runs. That is the thing this system exists to prevent.

## How others do it

| | Key in a header | Key in the address | No sign-in |
|---|---|---|---|
| Claude Code | `--header` on `claude mcp add`, kept in its settings file | yes | yes |
| VS Code, Cursor | `headers` in `mcp.json`, with prompted inputs in VS Code | yes | yes |
| Model APIs' MCP tools | a token or headers with each request | yes | yes |

Each of these puts the key where the agent's client runs. Here the agent never sees it: the broker sends it, as it sends a connector's.

## The design

### 1. How a remote server signs in

A remote server gains a sign-in, one of:

| `sign_in` | What the broker sends | Who gives the secret |
|---|---|---|
| `oauth` | MCP's authorization, as today | a person, on the service's page |
| `header` | each named header, its value a secret | a person, with their session |
| `address` | the server's whole address is the secret; the database keeps its origin alone | a person, with their session |
| `none` | nothing | nobody; refused unless the address is listed as private by the operator |

`POST /v1/mcp-servers` takes `sign_in`, `oauth` unless given, and for `header`, `headers`: the names of the headers that carry a secret. A server added with `oauth` behaves as today.

**Finding which applies.** When a person types an address, the console asks the server once with no token, as `discover` does today:
- An answer naming its protected resource's metadata offers OAuth first.
- Any other answer offers the other three, `none` only for a listed private address.

The person chooses. A server that answers both ways, such as one offering OAuth and personal keys, is added the way the person chose.

### 2. A key in a header

- **Names are checked when added.** A header name is letters, digits and `-`. The names HTTP and MCP use themselves are refused: `Host`, `Content-Type`, `Content-Length`, `Accept`, `Connection`, `Transfer-Encoding`, `Cookie`, `Mcp-Session-Id` and `Mcp-Protocol-Version`.
- **Values are given once each, by a person's session,** at `PUT /v1/mcp-servers/{name}/secrets/{header}`, as a connector's keys are. A value with a line break is refused. Putting a value again replaces it.
- **The broker keeps each value** in the secret store, as `<project id>-<server>-header_<name>`, beside today's OAuth tokens. The database keeps the names alone. The audit chain records `mcp.secret_set` with the header's name, never its value.
- **Tools are listed once every value is set,** as they are after an OAuth sign-in today.
- **Each request carries the headers** to the server's origin alone. Redirects are not followed, as today.
- **Answers are scrubbed** of every value before anything else reads them, as they are of OAuth tokens today.

### 3. An address that holds a key

Some hosted servers give each customer an address such as `https://mcp.example.com/u/3f9a.../mcp`, whose path is the key.

- **The person gives the whole address** as the server's secret, at `PUT /v1/mcp-servers/{name}/secrets/address`.
- **The database keeps the origin alone,** `https://mcp.example.com`, and the console shows that. The audit chain records the origin.
- **The broker refuses an address whose origin differs** from the one the server was added with. A person cannot later point the connection somewhere else by giving a new secret.
- **Answers are scrubbed** of the whole address and of its path.

### 4. No sign-in

- **Refused unless the operator lists the address as private.** The address must be one `FELLA_PRIVATE_ADDRESSES` lists, the setting that already lets the server call applications on its own network. The broker reads the same setting. A project's admin cannot make the broker reach a neighbour the operator did not list.
- **Plain `http://` is allowed** for a listed address alone, since a server on a company's own network often has no certificate.
- **A public server with no sign-in is refused** in this RFC: see the open questions.
- **Rules that do not change:**
  - A listed private server may name neighbours on the same network in its metadata, as `named` already allows.
  - A public server may never lead the broker into a private network.

### 5. A sign-in that stops working

A `header` or `address` server that answers 401 or 403 is recorded as a sign-in that stopped working (RFC 0016). It is told once, and listed until a person gives the secret again. The call fails with that reason, and the key is never in it.

### 6. Plugins

A plugin's waiting remote server whose headers carry a secret (RFC 0053) is added with `sign_in = "header"` and those headers' names. The person gives the values. One with none and an address the operator lists may be added with `none`. Otherwise it waits for OAuth, as today.

### 7. The console and the SDKs

- **The Tools page's add form** gains "How it signs in", with the choices section 1 finds. It also gains a field for each header's value or the address, which are never shown again once saved.
- **The server's page** shows the sign-in and the header names, with a way to give a value again.
- **The TypeScript and Python SDKs** gain the new fields and the secret call, regenerated from `openapi.json`.

## What does not change

- **Tools start off.** A person turns each on in the tool catalog.
- **Levels come from annotations.** `readOnlyHint` makes a read, and otherwise a tool deletes unless `destructiveHint` says it does not.
- **A changed description takes a tool out of the catalog** until a person reads it again.
- **Every answer is outside content,** so a sending tool waits after it (RFC 0050).
- **Limits per run and per day** (RFC 0016) apply as to any connection.
- **Agents never hold a server's key,** whatever the sign-in.

## Steps

1. **A key in a header:**
   - the `sign_in` and header-name columns on `agent_runtime.mcp_servers`;
   - `POST /v1/mcp-servers` and `PUT .../secrets/{header}`;
   - the broker sending, scrubbing and recording a stopped sign-in;
   - tests against an MCP stand-in on this machine that checks a header.
2. **An address that holds a key:** its secret, the origin kept alone, the same-origin check, scrubbing and tests.
3. **No sign-in** for listed private addresses: the broker reads `FELLA_PRIVATE_ADDRESSES`, with tests that an unlisted address and a public one are refused.
4. **Plugins' waiting servers** added with their header names. The console's form and server page.
5. **Docs:** the guide's Tools and Configuration pages, the control plane's README, the SDKs regenerated.

## Exit criteria

- A server on this machine that wants `X-API-Key` is added, its tools listed and one called. Its key is in no database row, audit event, answer or agent's sandbox.
- A wrong key is recorded as a stopped sign-in, told once and listed.
- An address holding a key is called. Its database row and audit events hold its origin alone, and a secret at another origin is refused.
- A server with no sign-in works at a listed private address and is refused at an unlisted or public one.
- A plugin's server with an `Authorization` header is added from its waiting entry.

## Open questions

1. **Public servers with no sign-in.** Some useful servers are public and take no key, such as documentation search. Allowing them is simple, but an agent could then send what it read to any public server a project adds. RFC 0050 already makes sending tools wait after outside content. The proposal is a later RFC with an operator's switch, once a project needs it.
2. **One key for several servers.** A company may use one key for several of its servers. This RFC keeps a value per server. Sharing values waits for a second real use.

## Step 1: built

Built 2026-12-18:

- **Storage.** Schema version 68 adds `sign_in` and `headers` to `agent_runtime.mcp_servers`. It only adds, and a server added before is `oauth`.
- **armory.** `mcp::SignIn` is a bearer token or headers. `mcp::check_header_name` refuses names HTTP and MCP set themselves. A value a header cannot carry is refused without quoting it. A 403 counts as a refused key for headers alone, since OAuth's 403 may be a scope.
- **The API:**
  - `POST /v1/mcp-servers` takes `sign_in` and `headers`, a name and value each. The values go to the broker as `header_<name>`, and the tools are listed at once.
  - `PUT /v1/mcp-servers/{name}/secrets/{header}` gives a value again. It records `mcp.secret_set` with the header's name, ends a lapsed sign-in, and lists the tools again.
  - The list answers `sign_in` and `headers`. A server signed in with headers refuses `/sign-in`.
- **The broker** lists and calls with the values, each on the run's grant, and scrubs them from answers. Removing the server removes them.
- **Plugins.** A plugin's waiting server whose headers carry secrets is added as `header` unless told otherwise, and needs a value for each of its headers.
- **Tests:**
  - armory: a stand-in that takes `X-API-Key`, with refused names and values.
  - The server: a server added with a key and called by an agent, a refused key lapsing the sign-in until it is given again, the audit chain without the key, and the keys gone on removal.
  - The plugin test now adds its server with its `Authorization` header.
- **The SDKs** are regenerated.
- **The console's form** waits for step 4.

## Step 4: built

Built 2026-12-18. Plugins' servers were done in step 1; this step adds the console.

- **The add form.** Add an MCP server asks how a server at an address signs in: on its own sign-in page, or with a key in a header.
  - With a key, it takes each header's name and whole value, up to eight. It lists the tools at once, with no sign-in page.
  - A plugin's server whose headers carry keys arrives set to keys, its header names filled in and fixed, needing a value for each.
- **The server's panel.**
  - It says where the keys go.
  - Its state reads "keys given", "keys missing" or, after the server refused one, "key refused".
  - "Give its key again" takes a new value, never shown, and lists the tools again.
- **Tried** in a browser against a stand-in of `/v1`, all requests as the API takes them:
  - adding a server with two headers;
  - giving a key again;
  - adding a plugin's server.

## Steps 2 and 3: waiting

An address that holds a key, and a server on a private address with no sign-in, are left until a project needs one. Each is small, and the design above still holds.
