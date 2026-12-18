# agent-armory

Connectors as data: a manifest file says how to sign in to a service and what each action sends and keeps, and one engine runs any action so described, the key never leaving the program that links it.

An agent that may act on GitHub, Linear or Notion should never hold their keys, and adding a service should not mean writing and releasing code. agent-armory is the library a trusted program (a broker that alone reads keys) links to do that: it reads a connector's manifest, checks it, and performs one action with a key borrowed for that call, putting the key only where the service's provider says.

| Part | What it is |
|---|---|
| A **provider** | how a service is signed in to: a bearer token, a key in a header or the query, or OAuth 2 with PKCE, whose tokens the program linking this keeps and refreshes |
| A **connector** | its hosts, its settings, and each action: words for people and for the model, a level (read, write, destructive), the input's schema, the request, paging and the answer kept; the settings an action `needs`, and its `check`s, guardrails passed before its request; and what it makes `after_sign_in`, such as a folder; how a file another connection made is saved into it (`saves`, RFC 0019 step 2), and how what changed at the service since a token is listed (`changes`, RFC 0020) |
| The **engine** | fills the request from the input and settings, sends it, follows the cursor, cuts the answer |
| **Recordings** | each manifest's tests: the request the engine must make and the answer to give it, run with no network |
| The **proxy** | the only way out of a sandbox whose code holds a stand-in token in place of a key: it reaches only the connector's hosts over HTTPS, and puts the key in where the provider says (control-plane RFC 0070, step 4) |
| The **catalogue** | the built-in providers and connectors in [`catalog/`](catalog/), compiled in |

## What it refuses, whatever a manifest says

- A request to a host the manifest does not list, or over plain HTTP, except to a private address a person set.
- A key anywhere but where its provider says: templates cannot name a key, and only the transport puts it on a request.
- A value filled into a path as more than one segment, or as none: `a/b` is sent as `a%2Fb`, and an empty value is refused. Only the manifest's own path may end with `/`.
- A redirect to a host the manifest does not list.
- An answer larger than the action's limit.
- An action missing a setting it `needs`, or failing one of its checks: the engine first asks the service (a GET) and finds the value the check names, such as a document's folders including the connection's folder. A check that cannot be made refuses too.
- Templates that compute: they fill values, take a default, or look a value up in a table the manifest writes out. Nothing else. The one more is `{{input | email}}`, which turns an input object into the message Gmail's API sends and refuses any header value holding a line break, so an input cannot add headers of its own.

## Use

```rust
use agent_armory::{Engine, Http, catalog};
use serde_json::json;

let github = catalog::find("github").expect("a built-in connector");
let engine = Engine::new(Http::new("my-broker"));
let answer = engine
    .perform(
        &github.manifest,
        &github.provider,
        "comment",
        &json!({ "number": 7, "body": "Planned." }),
        &serde_json::Map::from_iter([("repo".into(), json!("desk/work"))]),
        token.expose(), // borrowed for this call alone
    )
    .await?;
assert_eq!(answer, json!({ "id": 901 }));
```

## A manifest

[`catalog/connectors/github.toml`](catalog/connectors/github.toml) is a complete one: four actions, one of them paged over GraphQL, with its recordings. Check a manifest with `Manifest::check`, and run its recordings with `recording::run`.

## Drafting a connector

`fella connectors draft` writes a provider file and a connector file, with its recordings, from a service's OpenAPI 3 description, for a person to finish ([RFC 0059](../control-plane/docs/rfcs/0059-growing-the-catalogue.md)):

```sh
fella connectors draft https://example.com/openapi.json \
  --name desk --only listTickets,sendReply --out catalog
```

- One action for each operation, or for those `--only` names by operation id or tag; a description with more than 40 operations needs `--only`.
- Levels guessed towards caution: a `GET` reads, `POST`, `PUT` and `PATCH` write, `DELETE` destroys, and an operation whose words say it sends, publishes, posts, emails or charges is `public`.
- Answers cut to their first level, a wrapped list gathered, and a cursor followed when the description shows one.
- Each recording is the action run through the engine against the description's example; one made from a schema says `made_up = true`.
- The draft is checked and its recordings run before anything is written. It never overwrites a file, and it lists what to check: reads of strangers' text to mark `outside`, the words, the limits, and what it left out and why.

The description is JSON: one in YAML is converted first, such as with `yq -o json`.

A service's domain in place of a description is looked up in the [APIs.guru](https://apis.guru) directory, by `directory` ([RFC 0070](../control-plane/docs/rfcs/0070-bring-any-connector.md), section 1):

```sh
fella connectors draft stripe.com --only GetCustomers,GetCustomersCustomer
fella connectors draft googleapis.com --api tasks
```

- The domain's listing, `https://api.apis.guru/v2/{domain}.json`, names its APIs. A domain with several drafts none until `--api` names one by its service, such as `tasks`.
- The chosen API's OpenAPI 3 description is fetched from the directory's own address only. One in Swagger 2 only is refused.
- The connector file's header names the description's address, and its licence when the description gives one.
- `FELLA_APIS_GURU_URL` names another directory, such as a mirror.

## Code that is not a manifest, behind the proxy

Some connectors run code of their own, such as an Activepieces piece. That code is never given the key. `proxy::Proxy::start` runs a proxy on 127.0.0.1 for one call and gives the code three things: a stand-in token, an address for `HTTPS_PROXY`, and a certificate to trust. Then:

- **Only the connector's hosts, over HTTPS.** The proxy opens a tunnel (`CONNECT`) only to one of those hosts on port 443. It also accepts a request naming an `https://` address on one of them, which is how axios sends a request through a proxy. Plain HTTP and every other host are refused.
- **The proxy ends TLS itself.** It uses a certificate from an authority made for that proxy alone. Name constraints limit the authority to the connector's hosts, and its private key is dropped once the certificates are made.
- **The key goes only where the provider says.** The stand-in becomes the key in the bearer token, the provider's header or its query parameter, and nowhere else. A stand-in in a body stays a stand-in.
- **The key never comes back.** Answers are asked for without compression, and every occurrence of the key in them becomes the stand-in.
- **Every request is kept** (`Proxy::seen`), without the key.

Dropping the proxy stops it and forgets the key.

## Activepieces pieces

A connector of kind `activepieces` runs an [Activepieces](https://github.com/activepieces/activepieces) piece (MIT) in place of a request ([control-plane RFC 0070](../control-plane/docs/rfcs/0070-bring-any-connector.md), step 5):

```toml
[connector]
name = "desk_pieces"
kind = "activepieces"
provider = "desk"
hosts = ["api.desk.example"]
# …

[connector.piece]
package = "@activepieces/piece-desk"
version = "1.0.0"
auth = "oauth2"          # or "secret_text", or { custom = "botToken" }

[[action]]
name = "create_ticket"
piece_action = "create_ticket"
level = "write"
props = { title = "{{input.title}}", queue = "{{setting.queue}}" }
```

- **`pieces::Pieces::install`** installs the package at its exact version in a folder of its own, with npm's install scripts off. Nothing is installed when an action runs.
- **`perform`** runs the action:
  - **Sandbox:** macOS's sandbox, under the same profile as an MCP program. The one change is the network: none at all except the port where the call's proxy listens.
  - **Sign-in:** the piece's sign-in holds the proxy's stand-in token, in the shape `auth` names.
  - **The manifest's rules around it:** the input is checked against the schema, the settings an action `needs` must be set, the piece's inputs are filled from `props`, and the answer is cut.

It answers what the piece sent beside its answer, without the key.

`pieces::metadata` reads a piece's published metadata, and `pieces::draft` drafts a connector from it:
- **Actions and inputs** come from the piece's fields. Files, and fields that depend on another field's value, are left out and noted.
- **Levels** come from the piece's own classification.
- **The sign-in shape:** a secret text first, then a custom field holding a secret, then OAuth 2.
- **Hosts** are the ones the caller names.

The draft is checked before it is answered.

## Trying a connector with no account

`fella connectors stand-in` runs a local server that answers like the service, from the same API description: each operation's example, or an answer made from its schema. It accepts any key, checks the request's shape (the path, the method, required inputs and their types) and answers a clear error when it is wrong.

```sh
fella connectors stand-in desk.json --port 8790
```

Set the connection's base setting (`api` in a drafted connector) to `http://127.0.0.1:8790`, and each action reaches the stand-in in place of the service. The stand-in listens on this machine only; it is for trying and tests, never a connector.

## Status

Early development, not ready for use. Built: the format, the checker, the engine, recordings, levels, native manifests, OAuth 2 providers with PKCE and refresh (`oauth`), files a service answers, such as audio or images, for the caller to save ([RFC 0019](../control-plane/docs/rfcs/0019-files-a-service-makes.md)), and in the catalogue the web, Bluesky, GitHub, Linear, Google Drive, Gmail, Gmail inbox (read-only, for [connection events](../control-plane/docs/rfcs/0028-connection-events.md)), Google Sheets, ElevenLabs, fal.ai, Notion (one database's pages), Slack (one channel), Asana (one project), HubSpot (contacts and notes), Intercom (the inbox), Sentry (one project's issues) and SendGrid (mail from one sender). MCP servers' client (`mcp`): sign-in found from a server's metadata, a client registered with it, its tools listed with levels from their annotations, and called. Drafting a connector from an OpenAPI description (`agent_armory::draft`, run by `fella connectors draft`). A stand-in for trying a connector with no account (`agent_armory::stand_in`, run by `fella connectors stand-in`). The proxy for code that holds a stand-in token (`agent_armory::proxy`), and Activepieces pieces run behind it (`agent_armory::pieces`, macOS only for now). Not built yet: `fella connectors draft --words`, and MCP connections in the broker ([RFC 0059](../control-plane/docs/rfcs/0059-growing-the-catalogue.md)).

## Testing

`cargo test -p agent-armory` needs nothing else running.
