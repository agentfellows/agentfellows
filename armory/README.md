# agent-armory

Connectors as data: a manifest file says how to sign in to a service and what each action sends and keeps, and one engine runs any action so described, the key never leaving the program that links it.

An agent that may act on GitHub, Linear or Notion should never hold their keys, and adding a service should not mean writing and releasing code. agent-armory is the library a trusted program (a broker that alone reads keys) links to do that: it reads a connector's manifest, checks it, and performs one action with a key borrowed for that call, putting the key only where the service's provider says.

| Part | What it is |
|---|---|
| A **provider** | how a service is signed in to: a bearer token, a key in a header or the query, or OAuth 2 with PKCE, whose tokens the program linking this keeps and refreshes |
| A **connector** | its hosts, its settings, and each action: words for people and for the model, a level (read, write, destructive), the input's schema, the request, paging and the answer kept; the settings an action `needs`, and its `check`s, guardrails passed before its request; and what it makes `after_sign_in`, such as a folder; how a file another connection made is saved into it (`saves`, RFC 0019 step 2), and how what changed at the service since a token is listed (`changes`, RFC 0020) |
| The **engine** | fills the request from the input and settings, sends it, follows the cursor, cuts the answer |
| **Recordings** | each manifest's tests: the request the engine must make and the answer to give it, run with no network |
| The **catalogue** | the built-in providers and connectors in [`catalog/`](catalog/), compiled in |

## What it refuses, whatever a manifest says

- A request to a host the manifest does not list, or over plain HTTP, except to a private address a person set.
- A key anywhere but where its provider says: templates cannot name a key, and only the transport puts it on a request.
- A value filled into a path as more than one segment: `a/b` is sent as `a%2Fb`.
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

## Status

Early development, not ready for use. Built: the format, the checker, the engine, recordings, levels, native manifests, OAuth 2 providers with PKCE and refresh (`oauth`), files a service answers, such as audio or images, for the caller to save ([RFC 0019](../control-plane/docs/rfcs/0019-files-a-service-makes.md)), and in the catalogue the web, Bluesky, GitHub, Linear, Google Drive, Gmail, Gmail inbox (read-only, for [connection events](../control-plane/docs/rfcs/0028-connection-events.md)), Google Sheets, ElevenLabs, fal.ai and Notion (one database's pages). MCP servers' client (`mcp`): sign-in found from a server's metadata, a client registered with it, its tools listed with levels from their annotations, and called. Not built yet: MCP connections in the broker, and importing an OpenAPI description ([RFC 0013](../control-plane/docs/rfcs/0013-connectors-as-data.md)).

## Testing

`cargo test -p agent-armory` needs nothing else running.
