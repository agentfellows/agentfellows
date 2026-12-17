# RFC 0059: Growing the catalogue without writing connectors by hand

**Status:** Accepted, 2026-12-17; steps 1 and 2 built, step 1 without `--words`. Its commands are `fella`'s, under `fella connectors`, from 2026-12-17. Proposed 2026-12-03. Builds on [RFC 0013](0013-connectors-as-data.md) (connectors as data), whose step 6 it details.

## In one paragraph

A connector in armory is a file, so adding a service needs no code. But each file is still written by a person, and the catalogue has eleven. This RFC adds four things so the catalogue can grow to the services people actually use: a command that drafts a connector file from a service's published API description, with its tests; a stand-in server that answers like the service, so a connector can be tried end to end with no account; a reviewed list of the official MCP servers that companies run themselves, read from the official MCP Registry; and, last, the broker offering every connection as one MCP server to any AI app on the machine.

## Words used here

- **A connector file** (a manifest) says a service's address, how to sign in, and each action: the request it sends, the answer it keeps, and its level (read, write or destructive).
- **Recordings** are a connector file's tests: for each action, the request the engine must send and the answer to give back, played with no network.
- **An API description** is the file many services publish to describe their API, in the OpenAPI format: every address, what it takes and what it answers, often with examples.
- **An MCP server** is a service's own door for AI agents. When a company runs one, its actions can be used without any connector file.
- **The official MCP Registry** (`registry.modelcontextprotocol.io`) is the public list of MCP servers, with an API to search it.

## Why

Take a marketing agent for a small business. Its person wants it to add a launch to their calendar, draft the week's newsletter, post to Mastodon, and say how many people visited the site after a post. None of those services is in the catalogue. Each one written by hand is a day: reading the API's pages, writing the file, writing recordings, trying it. At that pace the catalogue stays small, and an application built on AgentFellows cannot offer the services its users ask for.

Most of that day is mechanical. The service has already written down every address, input and answer in its API description; a good share of services now run an MCP server of their own. What a person should still do is the judgement: which actions to offer, how risky each one is, and how to say what it does in plain words.

## How others do it

- **Composio, Nango and Pipedream** hold many integrations, but run them in their own cloud and hold their customers' tokens there; here tokens stay in the project's broker. Nango's licence is Elastic 2.0, not open source; Composio's runtime is not open.
- **Activepieces** (MIT) has over two hundred integrations, each a small TypeScript program, and offers all of them through one MCP server. Its integrations are a good reference for a service's quirks, but each is code, which this design avoids.
- **Tools generated from API descriptions** are many and poorly described when shipped as generated. Those who ship them well pick a few operations, rewrite the words, and mark the risky ones (RFC 0013, How others do it).

## The design

```mermaid
flowchart LR
    desc["A service's API description<br/>(OpenAPI)"] --> draft["fella connectors draft<br/>a connector file and its recordings"]
    draft --> review["A person trims it:<br/>which actions, levels, words"]
    review --> file["catalog/connectors/x.toml"]
    desc --> standin["fella connectors stand-in<br/>answers like the service"]
    file --> try["Tried end to end<br/>against the stand-in"]
    standin --> try
    reg["Official MCP Registry"] --> list["catalog/mcp.toml<br/>reviewed official servers"]
    file --> broker["fella-broker"]
    list --> broker
    broker --> door["Step 5: one MCP server<br/>for any AI app on the machine"]
```

### 1. Drafting a connector file from an API description

`fella connectors draft <address or file of an API description>` writes a connector file and its recordings, for a person to finish.

- **What it fills in.** The hosts and base address; the provider, from the description's security section (an API key in a header, a bearer token or OAuth 2 with its addresses); and one action for each operation, with its input as the operation's parameters and body, its request, and its paging when the description shows a cursor or page number.
- **Levels, guessed safely.** A `GET` is read, a `POST`, `PUT` or `PATCH` is write, a `DELETE` is destructive. An operation whose words say send, publish, post, email or charge is marked `public` (RFC 0057). The guess only ever errs towards more caution; the person may lower it.
- **What the answer keeps.** The fields the description's answer lists, at most the first level and arrays cut, so an answer stays small; the person widens it where an action needs more.
- **Recordings from the examples.** Each operation's example request and answer become a recording. An operation with no example gets one made from its schema, marked `made_up = true`, so the person knows it proves less.
- **Words.** The description's own summaries are copied as `about` and `description`. With `--words`, a model rewrites them for people and for agents, and the cost is printed first. Nothing else is written by a model.
- **Big APIs.** A description with more than 40 operations drafts none until `--only` names the operations or tags wanted. A connector is a choice of actions, not a copy of an API.
- **Nothing ships unchecked.** The draft is a file like any other: `Manifest::check` and its recordings must pass before it joins the catalogue, exactly as for a file written by hand.

### 2. A stand-in that answers like the service

`fella connectors stand-in <API description> --port <n>` runs a local server that answers each operation with its example, or with an answer made from its schema. It accepts any key and checks nothing but the request's shape: the path, the method, required inputs and their types, and answers a clear error when they are wrong.

A connection is pointed at it through the connector's `base_setting` (as the Notion connector already does for its tests), which only a person may set. So an application can try the whole path with no account at the service: an agent is given the action, calls it, the call goes through the gateway, the policy and the broker, the stand-in answers, and the agent reads the result.

The stand-in is for trying and for tests; it never runs in a project's broker and is not a connector.

### 3. The official MCP servers, as a reviewed list

`catalog/mcp.toml` lists MCP servers that a company runs for its own service, each with its address, the company, its sign-in (from the server's metadata, as `mcp` already reads it) and the date it was last checked.

- `fella connectors registry` reads the official MCP Registry by search and by `updated_since`, and prints servers that are remote, run by the service's own company (the registry's namespace matches the service's domain), and not yet listed. A person adds the ones worth listing. Nothing joins the list by itself: a server's tools reach agents, so a person decides.
- The registry's own guidance is that applications read it through a list of their own rather than directly; this is that list.
- A listed server is connected exactly as any MCP server is today: signed in through the broker, its tools given levels from their annotations, every write tool asking first until a person says otherwise.
- When the company adds a tool to its server, it appears in the connection's tools at the next listing, with no release. When it removes one, it disappears and any agent given it loses it.

### 4. Checks every connector passes

Whichever way it was made, a connector joins the catalogue when:

1. `Manifest::check` passes and its recordings pass (an MCP server: its listing passes against a recorded MCP session, as `tests/mcp.rs` does);
2. it has been tried end to end against the stand-in, or for an MCP server a recorded one;
3. its `tried` field says when someone last ran each action against the real service, or is empty. The catalogue lists `tried` so an application can mark a connector as tried or not.

### 5. Later: every connection as one MCP server

`fella-broker` may offer a project's connections, at the levels a person set, as one MCP server on the machine, so any AI app a person uses there (a desktop assistant, an editor) reaches the same services through the same broker, with keys never leaving it and every write still waiting for a person. This is the gateway's MCP door (`server/src/mcp.rs`), opened to a person's own apps with a key of their own; its scopes and how a person approves an app are left to their own RFC once steps 1 to 4 are used.

## What does not change

- The broker is the only program that reads a key or a token.
- Every rule of RFC 0013 holds for a drafted file: listed hosts, HTTPS, a key only where its provider says, answers cut, templates that only fill values.
- A destructive action starts Off; a `public` action asks first.

## Steps

1. `fella connectors draft`, with recordings from examples, safe levels, `--only` and `--words`; tested on three published API descriptions of different shapes (a key in a header, bearer, OAuth 2).
2. `fella connectors stand-in`, and a test that drafts a connector, starts the stand-in, connects to it through `base_setting` and has a run call each action.
3. `catalog/mcp.toml`, `fella connectors registry`, and the catalogue listing them beside the files.
4. `tried` in the manifest and the listings.
5. Every connection as one MCP server, in its own RFC.

## Exit criteria

1. A connector drafted from a published API description, trimmed by a person, passes its recordings and is used by an agent in a run against the stand-in, with no account at the service.
2. A company's official MCP server, added from the reviewed list, is connected and its new tool appears with no release.
3. No step adds a place a key is held, or a way for an agent to reach a host its connector does not list.

## Decided

On 2026-12-17, each as recommended:

1. **Words by a model.** `--words` is offered: it prints the cost first, and a person's review stays required.
2. **Activepieces as a reference.** A draft that read one of Activepieces' MIT-licensed integrations for a service's quirks says so, with the licence, in the file's header comment.
3. **The stand-in in the catalogue's tests.** Every drafted connector in the catalogue is tried against its stand-in in CI.

## Step 1: built

The command was first `armory draft`, a program of armory's own. On 2026-12-17 it moved into `fella`, the one command line of AgentFellows, as `fella connectors draft`; the drafting stays in armory's library (`agent_armory::draft`), which the server will call for RFC 0070's project connectors. The later steps' commands are `fella connectors stand-in` and `fella connectors registry`.

`fella connectors draft`, built 2026-12-17 without `--words`, which follows as its own change: it needs a model's key on the machine that drafts, and a price to print first.

```sh
fella connectors draft <API description: a file or an https address> \
  [--name NAME] [--category CATEGORY] [--only ID_OR_TAG,...] [--base https://...] [--out DIR]
```

It writes `DIR/providers/NAME.toml` and `DIR/connectors/NAME.toml`, never over a file that exists, and lists what a person should check. Beyond section 1:

- **Each recording is the drafted action run through the engine** against the description's example answer, with the status the description gives, so a draft passes its own recordings. A recording with no example of the service's own says `made_up = true`, a new optional field of a recording.
- **The sign-in is the first the operations ask for that armory sends.** A description that offers HTTP Basic or a bearer token is drafted with the bearer token; one that offers only Basic, a cookie or OAuth 2 without the authorization code flow is refused with why.
- **A list is found where an answer wraps one:** a bare list, or an object whose one list is under a list's name (`data`, `items`, `results` and the like) or whose other fields only count or page it. A thing with a list among its fields, such as a ticket's tags, is answered as the thing.
- **A cursor is followed** when the description shows a query parameter that takes one and an answer that gives the next and says whether there is more, at the top or one object down. Paging by page number is noted and reads one page.
- **What it leaves out, with why:** a write whose body is not JSON (a form or a file), an operation that needs a header or cookie parameter, an OpenAPI 2 description, and a description in YAML, which is converted to JSON first. An optional body that is not JSON on a read or a delete, as some descriptions list on every operation, is left off.

Tried on three published descriptions, each drafted into files that pass `Manifest::check` and their recordings:

| Description | Sign-in | Operations asked for | Drafted |
|---|---|---|---|
| Stripe's (8.3 MB, 612 operations) | bearer, of HTTP Basic or bearer | 5 by id | 4; `POST /v1/customers` left out, its body a form |
| Box's (1.8 MB) | OAuth 2, authorization code | 4 by id | 4 |
| The Swagger Petstore's | a key in the `api_key` header | 3 by id, `--base` given for its relative server | 3 |

Asked for all of Stripe's operations, it drafts none and says to name them with `--only`. The tests are `armory/tests/draft.rs`, on three descriptions of the same three shapes.

## Step 2: built

`fella connectors stand-in`, built 2026-12-17, with the stand-in in armory's library (`agent_armory::stand_in`):

```sh
fella connectors stand-in <API description: a file or an https address> [--port N]
```

It listens on 127.0.0.1 only, port 8790 unless given, prints each operation it answers, and runs until Ctrl-C. Beyond section 2:

- **Paths are answered from the root,** as the description writes them, so a connection's base setting is the stand-in's address alone: `http://127.0.0.1:8790`. The engine takes plain HTTP there because a person set it and the address is this machine's.
- **Of the paths that fit, the one with fewest parameters answers:** `/tickets/open` before `/tickets/{id}`. A path that fits with another method answers 405 and names the methods it takes; no path, 404.
- **What it checks:** path and query values against their types (integer, number, boolean), required query parameters, a required JSON body, the body's required fields and its first-level types. A field that is `null` passes, as descriptions often leave out that a field may be null. Errors are JSON with the words under `message` and `error.message`.
- **The answer** is the success the description lists first, with its status (a 204 has no body), its example or one made from its schema. A list that says whether there is more says there is none, so a connector reads one page.
- **Each connection carries one request** and closes. A request is read up to 64 KB of headers and 4 MB of body, with a `Content-Length`.

The test is `armory/tests/stand_in.rs`: the three descriptions are drafted, each served by a stand-in on a free port, the connection's `api` setting pointed at it, and every drafted action performed by the real HTTP engine, its answer the one its recording expects. The drafts of Stripe's, Box's and the Swagger Petstore's descriptions from step 1 were tried the same way: all eleven actions answered as recorded.

Exit criterion 1, a drafted connector used by an agent in a run against the stand-in, waits for project connectors (RFC 0070 step 3): a drafted connector cannot yet be given to an agent without joining the catalogue.
