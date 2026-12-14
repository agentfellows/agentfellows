# RFC 0013: Connectors as data

**Status:** Accepted, 2026-11-02, with every open question answered as recommended. Steps 1 to 4 built (the engine, levels and policy, OAuth sign-in, MCP servers); steps 5 and 6 (the catalogue API, importing an OpenAPI description) not yet. Step 1: [`armory/`](../../../armory/), with GitHub run by its engine. Builds on [RFC 0002](0002-connectors-and-the-broker.md), [RFC 0009](0009-connections-application-calls-and-provider-keys.md), [RFC 0011](0011-deciding-with-or-without-a-passkey.md) and [RFC 0012](0012-web-search-with-the-model-providers-key.md).

## Summary

Today a connector's manifest is Rust, and each of its actions is a Rust adapter compiled into `fella-broker`, so every new connector is a release. This RFC makes a connector a file. A manifest, checked against a schema, says how to sign in, which hosts it reaches, and what each action sends and keeps; one engine inside the broker runs any action so described. Sign-in is its own catalogue of **providers**, shared by every connector of the same service. A connector may instead be an **MCP server** the broker reaches for the project, or stay **native** Rust where data cannot express it. Every action carries a **level**, read, write or destructive, and the project's **policy** for it: allow, ask first, or off. Manifests come from a reviewed **catalogue**, from an **OpenAPI description**, or from a **description in words** that a model drafts; whichever way, a manifest is data and never runs before a person saves it.

The rule that makes this safe is unchanged from RFC 0002: the broker is the only program that reads a key or a token, and an agent receives an action's outcome, never its key.

## Why

- **Adding a connector should not take a release.** The manifest is already data in spirit (RFC 0002 calls it so), but it is compiled; the adapters behind it are code for every service.
- **Most services sign in with OAuth.** RFC 0002 and 0009 take pasted keys only. Google, Slack, Notion and Linear expect an authorization flow, tokens that expire, and refresh.
- **Many tools already exist as MCP servers,** including aggregators that front hundreds of services. A project should be able to use one without its keys leaving the broker.
- **An action's risk should be readable and settable.** `needs_approval` is one flag per action. A person needs to see what an action can do and choose, per action, whether it runs, waits for them, or is off.

## How others do it

The integration platforms that grew to thousands of services converged on the same shape, which this RFC follows:

- **Declarative for the common case, code for the rest.** Make's custom apps and Airbyte's low-code connectors are files of requests and mappings; Zapier offers a visual builder beside a code CLI; Airbyte and n8n keep code for what files cannot say.
- **Sign-in as its own catalogue.** Nango keeps each service's OAuth endpoints and quirks as data, apart from what is done once signed in, so many integrations of one service share one sign-in.
- **Generation, reviewed.** Tools generated from OpenAPI descriptions are many and poorly described; those who ship them pick a few, rewrite the words and mark the risky ones. Drafts written by a model are tested before they ship.
- **MCP as the way out.** Platforms now expose their actions as MCP servers, so any agent framework reaches them through the protocol rather than a library.

They all run integrations in their own cloud and hold their customers' tokens. Here the tokens stay in the project's broker.

## The design

```mermaid
flowchart TB
    subgraph data["Data, checked against a schema"]
        prov["providers/<br/>how to sign in: api key, bearer, OAuth 2"]
        man["connectors/<br/>hosts, actions, levels, tests"]
    end
    subgraph server["fella-server"]
        cat["Catalogue and connections"]
        pol["Policy per action:<br/>allow, ask first, off"]
        gw["Tool gateway"]
    end
    subgraph broker["fella-broker, the only reader of keys and tokens"]
        signin["Sign-in: OAuth flow, refresh"]
        http["HTTP engine"]
        mcp["MCP client"]
        native["Native adapters"]
    end
    store[("Secret store")]
    prov --> cat
    man --> cat
    cat --> pol --> gw
    gw -->|"perform, with the run's grant"| broker
    signin --> store
    http --> store
    mcp --> store
    http --> svc["The service's API"]
    mcp --> msrv["A remote MCP server"]
    native --> svc
```

### Providers: how to sign in

A provider is one service's sign-in, written once and named by every connector of that service.

```toml
[provider.google]
title = "Google"
kind = "oauth2"
authorize = "https://accounts.google.com/o/oauth2/v2/auth"
token = "https://oauth2.googleapis.com/token"
pkce = true
refresh = true
extra_authorize = { access_type = "offline", prompt = "consent" }

[provider.brave]
title = "Brave Search"
kind = "api_key"
header = "X-Subscription-Token"
```

Kinds: `bearer`, `api_key` (a header), `query_key` (a query parameter, for services that take nothing else), and, from step 3, `basic` and `oauth2` (authorization code with PKCE, refresh). The broker runs the OAuth flow itself: it makes the authorization address with a one-time state, receives the code at the server's callback, exchanges it, stores the access and refresh tokens as the connection's secrets, and refreshes them before they expire. The tokens are read by the broker alone, as keys are. A refresh that fails marks the connection as needing sign-in again and tells the project's people through its notices. An `oauth2` provider also takes a pasted token for a project's own account, where the service issues one (an internal integration secret, a bot token, a personal key), so a project using its own account needs no approval page and no registered client.

**OAuth clients.** A service only completes a flow for a registered client. A provider says which of these it allows, in this order of preference:

1. **A public client with PKCE and a loopback address,** where the service supports desktop clients (Google, Microsoft, GitHub's device flow). The app is the provider's, never a connection's: the application that uses the server gives its own with its key (`PUT /v1/sign-in-apps/{provider}/application`), because the service's approval page shows the registered app's name, and a person should read the name of the application they chose. A person signing in sees only the service's button. Its secret, where the service issues one to a desktop client, protects nothing, as any copy of the application holds it: the code returns to the person's own machine and the broker exchanges it with a one-time PKCE proof, so the tokens go from the service straight to the broker.
2. **The project's own client,** registered by a person with the service and its id and secret given to the broker, as a key is (`PUT /v1/sign-in-apps/{provider}/own`, a passkey session's alone). Always possible, if tedious. When a project has its own, a sign-in uses it instead of the application's; removing it goes back to the application's. Tokens remember the app they were issued to, and only that app refreshes them, so a connection signed in with an app that is gone asks a person to sign in again.
3. **A hosted relay** that holds a registered client's secret and returns the tokens to the project's broker. Not in this RFC: the tokens would pass through a third program.

**Signing in that people trust.** The approval page is where a person decides to trust the application, so the server supports, for every OAuth provider:

- **The least scope.** A connector asks only for the scopes its actions need, and the server refuses a connection that asks for more than its manifest lists.
- **A screen before the service's page,** for the application to show: the scopes asked, in words, that the tokens stay with the broker and never reach an agent, and how to revoke. `GET /v1/connections/{name}/sign-in` returns those words with the address to open.
- **Revoking at the service.** Removing a connection calls the provider's revocation address, where it has one, before deleting the tokens, so the application leaves the person's list of connected apps at the service.
- **What was granted,** kept with the connection: the scopes the service actually gave, which may be fewer than asked, shown with the connection and checked before each action.

Verification of a registered app by the service (its name, logo and policy shown instead of an "unverified app" warning) is the registering application's to do; the server only needs the client id.

### Connectors: what an action does

A connector names its provider, the scopes it asks for, the hosts it may reach, and its actions.

```toml
[connector]
name = "linear"
title = "Linear"
provider = "linear"
scopes = ["read", "write"]
hosts = ["api.linear.app"]
limits = { per_minute = 30, per_day = 2000 }

[[action]]
name = "issues"
about = "List open issues in a team"
description = "List the open issues of a Linear team, newest first. Use it before creating an issue, to avoid duplicates."
level = "read"
outside = true
input = { type = "object", required = ["team"], properties = { team = { type = "string" }, limit = { type = "integer", maximum = 50 } } }
request = { method = "POST", path = "/graphql", json = { query = "query($t:String!,$n:Int){ team(id:$t){ issues(first:$n, filter:{state:{type:{neq:\"completed\"}}}){ nodes { identifier title url } } } }", variables = { t = "{{input.team}}", n = "{{input.limit | 20}}" } } }
answer = { items = "/data/team/issues/nodes", keep = ["identifier", "title", "url"] }

[[action]]
name = "create_issue"
about = "Create an issue"
description = "Create a Linear issue in a team with a title and a description in Markdown."
level = "write"
request = { method = "POST", path = "/graphql", json = { query = "mutation($i:IssueCreateInput!){ issueCreate(input:$i){ issue { identifier url } } }", variables = { i = { teamId = "{{input.team}}", title = "{{input.title}}", description = "{{input.body}}" } } } }
answer = { keep = ["/data/issueCreate/issue"] }
```

The manifest's parts:

| Part | What it says |
|---|---|
| `about`, `description` | words for people, words for the model (two texts, as tools already have) |
| `level` | `read` looks only; `write` changes something; `destructive` deletes or cannot be undone |
| `outside` | its answers carry text from strangers |
| `input` | JSON Schema the gateway checks every call against |
| `request` | method, a path under one of the hosts, query, headers that are not secrets, a JSON or form body; values are templates |
| `answer` | where the list is, which fields to keep, the size kept, anything else dropped; or an answer built from the input and the service's answer (`{{answer.id}}`), for a service that answers more than callers want |
| `paging` | how to follow a cursor or a next link, and at most how many pages |
| `errors` | which statuses mean "try later", "sign in again" or "refused", with the service's message kept |
| `tests` | recorded requests and answers (below) |

**Templates fill values; they do not compute.** A template names a value, `{{input.x}}`, `{{setting.x}}` or a setting's part, `{{setting.repo.owner}}`, and may take a default, `{{input.limit | default(20)}}`, or look the value up in a table the manifest writes out, `{{input.closed_as | map(completed=closed, not_planned=closed, *=open)}}`: a table is data, as the rest of the manifest is. There are no loops, conditions or functions. A value that is one template whole keeps its input's type, a number staying a number; a template inside a longer string is text, escaped for where it lands. A path's templates are encoded as one path segment each, so an input cannot add a segment or a query. In the Linear example the GraphQL query itself is constant and the input only fills its variables, so an agent's input cannot change the query. An action that needs logic is native.

**Rules the engine enforces whatever a manifest says:**

1. A request goes only to a host the manifest lists, over HTTPS, and redirects are followed only to listed hosts. A person, and only a person, may allow plain HTTP for hosts they name on a private network or the broker's own machine, for a project's internal systems.
2. A key or a token is put only where its provider says, in the sign-in part of the request. No template can name a secret, so no manifest can send one in a path, a query or a body.
3. A setting that changes where a request goes (an account's own server address) is set only by a person (RFC 0002's `sends_key`).
4. An answer is cut to its kept fields and to a size limit before it leaves the broker, and marked as from outside when the action says so.
5. Each call is a broker action with the run's grant, recorded as today.

### MCP servers as connectors

A connector may be a remote MCP server instead of actions written out:

```toml
[connector]
name = "acme_tools"
title = "Acme tools"
kind = "mcp"
url = "https://mcp.acme.example/mcp"
provider = "acme"        # the server's OAuth, found from its metadata when it has one
```

When a person adds it, the broker signs in (MCP's own OAuth, with dynamic client registration where the server offers it), lists the server's tools, and the server proposes each as an action: its description for the model, a level from the tool's `readOnlyHint` and `destructiveHint` (destructive when it says nothing), `outside` true. A person reads the list and chooses which to keep and each one's policy before any agent may be given them. A call is the broker's `tools/call` on the server with the stored token. When the server's list changes, new tools wait off until a person keeps them, and a tool whose description changed waits until a person reads it again, so a server cannot change what an agent is told without a person seeing it.

A server may also be a local program the broker starts, as it starts a model provider's service (RFC 0009), with the connection's secrets in its environment; added only by a person, and later run in a sandbox. It is a project's way to add its own code in any language, as native adapters are this repository's.

### Native connectors

A manifest with `kind = "native"` names a Rust adapter compiled into the broker. It keeps everything else: provider, level, policy, limits, words. Today's `web` (search relayed through a model provider), `bluesky` (its sessions and rich text) and the model providers stay native. `github` moves to the HTTP engine as the proof that the engine is enough.

### Guardrails in the manifest

A service's own permission is often wider than what an application means to allow: Google has no permission for one folder. A manifest narrows it with data the broker enforces, as agents never hold the token. An action's `needs` names settings it refuses to run without; each of its `check`s is a GET the engine makes first, refusing unless the answer holds what the check names, such as a document's `parents` including `{{setting.folder}}`. A check that cannot be made refuses too. A setting marked `guards` keeps actions to a place, so only a person's session may change it. A connector's `after_sign_in` makes what its guardrails name, such as Google Drive's folder, with the access just granted, keeping the answer as that setting while it is not set. Google Drive keeps every action to one folder this way; the same fields keep Slack to its channels or Notion under one page.

### Level and policy

A level is what an action can do; a policy is what the project lets it do. Each action has a default policy from its level, which a person may change per connection and, more strictly, per agent:

| Level | Default policy |
|---|---|
| `read` | allow |
| `write` | allow, or ask first when the manifest says so (a public post) |
| `destructive` | off |

`ask first` is RFC 0011's approval, decided by a passkey or a session as that tool's setting says. An agent's own policy may only tighten its project's. The gateway checks the policy with the rest of a call; an action that is off is not in any agent's catalog.

### Catalogue

The catalogue is a folder of provider and connector files in this repository, `armory/catalog/`, compiled into the library, each with a version and its content's hash. The server lists it at `GET /v1/catalog`; a person adds a connection from it, and the connection keeps the version and hash it was added at. An update to a manifest in the catalogue is shown as a change to accept, never applied by itself. A project may also hold its own manifests, made by import or by description; they are the project's data, listed beside the catalogue's.

### From an OpenAPI description

`POST /v1/catalog/import` takes an OpenAPI document and returns a draft: a provider from its security schemes, and one candidate action per operation with its schema, path and method, a level from the method (`GET` read, `DELETE` destructive, the rest write), and the description as written. A person, or an application on their behalf, picks a few, rewrites the words, checks each level, and saves. A model may help pick and word them; what it writes is the same draft, and nothing runs before it is saved.

### From a description in words

An application may give a model a person's description ("post to our Discord channel") and the service's documentation, and ask it for a draft manifest in this format. The server takes it as it takes any draft: checked against the schema and the rules above, and saved only by a person.

### Tests by recording

A manifest's `tests` are recorded exchanges: an action's input, each request the engine must make (its method, its address, and the body's fields that matter), and the answer to give back, with what the action must return or the words its error must contain. The key is never in a recording: only the transport puts it on a request, and the replay is a transport of its own. The schema check runs them with no network, so a manifest is tested where it is written, in the catalogue's CI, and when imported. A person can record a pair by calling an action once on their own connection; the secret is never written into it.

## Where the broker runs

The broker is part of a deployment: a running server and broker, operated by someone, on a machine, in a hosted service, or in an organisation's own cloud. Tokens are held by the broker of the deployment a connection belongs to, in the store that deployment chose behind agent-coffer's store interface. This repository holds no token, because it is software each deployment runs for itself; an application built on the server holds none either, as it reaches connectors only through the server.

| | On one machine | A hosted service | An organisation's own cloud |
|---|---|---|---|
| OAuth code returns to | `localhost` | a public HTTPS address | the organisation's address, or a trusted router |
| Tokens stored in | the machine's keychain | a vault, one isolated broker per project | the organisation's vault |
| Who holds custody | the person running it | the service's operator | the organisation |

1. **The broker makes the call.** An agent never receives a token, not even a short-lived one: a token is usable for anything it allows, and a call made with it is neither checked nor recorded as an action.
2. **Not a proxy.** The broker performs only actions written in a manifest, to its listed hosts, with checked inputs and the action's policy; no agent asks for a URL to be fetched with a token.
3. **Routing a code is not keeping a token.** Where a service returns codes only to a public HTTPS address, a router may receive the code and pass it on to the right deployment's broker without storing it; the broker exchanges it and keeps the tokens.
4. **A connection belongs to one deployment.** Tokens are never copied between deployments; a project in two places signs in twice.

## Where it lives

A new product of this repository, agent-armory, in its own folder and crate, usable on its own as agent-coffer is: the schema, the template filler, the HTTP engine, the MCP client, the OpenAPI importer and the test runner. `fella-broker` links it to perform actions and to sign in; `fella-server` links it to check and list manifests and policies. The catalogue is a folder beside it. Others may link it into their own trusted program the same way, with a small CLI to check a manifest, run its recorded tests and import an OpenAPI description. Unlike an integration service, it runs no server of its own and keeps no tokens of its own: the program that links it holds them. It is a library, not a framework embedded in agents: an agent framework reaches connectors through the server's MCP gateway, so the keys never enter its process.

## Steps

1. **The format and the HTTP engine.** The schema, templates, the engine and its rules, recorded tests; `github` as a file, performed by the engine. Exit: the GitHub connector's tests pass with no GitHub adapter in the broker. Built: `armory/`, its catalogue holding GitHub, and the broker running any catalogue connector through the engine; the server's GitHub test passes unchanged. The web and Bluesky stay native until their manifests can say `kind = "native"`, with step 2.
2. **Levels and policy.** `level` on every action, the policy per connection and per agent, the gateway checking it, off actions out of the catalog. Exit: a destructive action is off until a person turns it on, and an agent's tighter policy holds. Built on the server: every action's level in its manifest and in `GET /v1/connections`; Off is an action left out of the project's tool catalog, Ask first the catalog's approval, and only a person's session adds a destructive action; an agent's settings may name tools it must ask first for (`ask_first`). The web and Bluesky are catalogue files too, `kind = "native"`, run by the broker's own code.
3. **Providers and OAuth.** The provider files, the flow, token storage and refresh, a connection needing sign-in again. Exit: a connection to one OAuth service is made, used by an agent, and keeps working past its first token's expiry. Built against a stand-in for Google: providers of kind `oauth2`, `POST /v1/connections/{name}/sign-in` by a person's passkey session, `/v1/oauth/callback` matching a state begun within ten minutes, once, the code exchanged with the PKCE verifier only the broker holds, the tokens kept as the connection's first key and refreshed a minute before they run out, one refresh at a time, and signing out revoking them at the service. Google Drive is the first OAuth 2 connector, with the scope `drive.file`. A connection whose refresh fails tells the caller to sign in again; a notice to the project's people waits for its own change. Trying it with Google itself needs a registered Google app. The registered app is the provider's sign-in app, set once by the application or by the project (`/v1/sign-in-apps`), never a setting of each connection, so signing in is only the service's button.
4. **MCP servers.** Remote servers with their OAuth, and local programs the broker starts; tools proposed with levels, kept by a person, changes held. Exit: an agent calls a kept tool of a remote server and of a local one; a new tool on either stays off. Built for remote servers: `armory::mcp` finds a server's sign-in from its metadata, registers the application with it once (RFC 7591) and signs in with PKCE and the server as the token's resource (RFC 8707); `/v1/mcp-servers` adds one by its address (a passkey session's), signs in, lists its tools with levels from their annotations, each off until added to the catalog as a connector's action is (one that deletes only by a person), and lists them again, a changed tool leaving the catalog. The broker keeps the registration and tokens, refreshes them and makes each call. Checked against Linear's server's metadata on 2026-11-02. Waiting: local programs the broker starts, limits on a server's calls, and a notice when its sign-in stops working.
5. **The catalogue.** `GET /v1/catalog`, versions and hashes, accepting updates. Exit: a connection is added from the catalogue and an update to its manifest waits for a person.
6. **OpenAPI import and drafts.** `POST /v1/catalog/import`, `POST /v1/catalog/drafts` for a manifest written by hand, the project's own manifests, pasted tokens for OAuth providers, plain HTTP for named private hosts. Exit: a service with an OpenAPI description becomes a working connection with three chosen actions and no code.

## Not in this RFC

- **Triggers:** a service telling the project something happened (a new issue, a message), to wake an agent. It needs incoming webhooks or polling and its own RFC.
- **A hosted OAuth relay,** and anything that holds tokens outside the project's broker.
- **Code in manifests,** in any language, including WASM. Native adapters stay the way to add logic.
- **Hosted deployments and the code router** they need for services that return codes only to a public HTTPS address: their own RFCs, on the boundary in Where the broker runs.

## Open questions, answered 2026-11-02 as recommended

1. **The library's name and folder.** Recommended: `armory/`, the crate `agent-armory`.
2. **The catalogue with this repository.** Recommended: a folder of this repository, public when the repository is; manifests hold no secrets.
3. **OAuth clients.** Recommended: each application registers its own clients and fills the client id; public clients with PKCE where a service allows them, and a project's own client always; a relay waits for its own RFC.
4. **Local MCP servers.** Recommended: yes, started by the broker, added by a person only, in a sandbox later.
5. **The default for destructive actions.** Recommended: off, rather than ask first.
