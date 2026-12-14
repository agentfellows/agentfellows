# RFC 0009: Connections, application calls and provider keys

**Status:** Accepted, 2026-10-26, with every question answered as recommended; built.

## Summary

Three things a project's keys cannot do yet, designed together because each changes how a key is named or who may use it. A project may set up a connector more than once, as named **connections**, so two Bluesky accounts can live side by side and each agent is given only the accounts it may use. An **application may call** a connector action itself, with its API key, for work no agent does, such as keeping a GitHub repository's issues in step with its own records; GitHub becomes a built-in connector for it. And a **model provider's key** is kept in the broker's store like any other, and handed by the broker to the one program that needs it, agent-workspace's service in front of that provider, so no other copy of the key is kept anywhere.

## Why

RFC 0002 gave each connector one set of keys per project. A project that posts from a company account and a founder's account cannot do it. An application with work of its own on an outside service, not an agent's, has no way to use a key without reading it, so it keeps a second store and a second broker beside the server's. A model provider's key, the most expensive key a project has, is read from a store the server does not know of, by a script, and put in a service's environment. Each of these is a second place a key lives: what the broker exists to prevent.

## Connections

```mermaid
flowchart LR
    C[connector bluesky] --> A[connection bluesky<br/>company account]
    C --> B[connection founder_bluesky<br/>founder's account]
    A --> T1[bluesky.search<br/>bluesky.post]
    B --> T2[founder_bluesky.search<br/>founder_bluesky.post]
    T1 --> Ben[Ben may post as the company]
    T2 --> Ada[only Ada's agent may post as the founder]
```

1. **A connection** is a connector set up in a project under a name: lower-case letters, digits and underscores, 2 to 40 characters, unique in the project. Each has its own keys and settings (a Bluesky connection its handle and server). A project's first connection of a connector is named as the connector, `bluesky`, so a project that never adds a second sees nothing change.
2. **Tools.** A connection's actions are tools named `<connection>.<verb>`: `bluesky.post` for the first, `founder_bluesky.post` for another. Everything the server does with a tool works unchanged: an agent is given the tools by name, the guardrail policy names them, an action that needs approval waits as a proposal that shows its tool and so its account, limits are counted per tool's connection. An agent cannot reach an account it was not given, because a tool it was not given is not in its catalog.
3. **Keys** are named `<project id>-<connection>-<secret>` in the store, so two connections never share one. The broker renames a project's existing keys, `<project id>-<secret>`, to their connection's names once, at its first start on this version, and records `secret.renamed` for each, without the value.
4. **Routes.** `GET /v1/connections` lists them with their connector, settings and which keys are set. `POST /v1/connections` with `{connector, name}` adds one, `DELETE /v1/connections/{name}` removes it with its keys and tools, both by a person's session only, as keys are. Keys and settings move under `/v1/connections/{name}/...`; the `/v1/connectors/{name}/...` routes stay and mean the connection named as the connector.

## Application calls

```mermaid
sequenceDiagram
    participant App as the application
    participant S as fella-server
    participant B as fella-broker
    participant G as GitHub
    App->>S: POST /v1/connections/github/calls {action: github.issues}
    S->>S: key's scope? action allowed for the application? limits?
    S->>S: a grant for key:K, this action, one minute
    S->>B: perform github.issues for key:K
    B->>G: HTTPS, the token added here only
    G-->>B: issues
    B-->>S: issues, any trace of the token removed
    S-->>App: issues; connector.called and secret.used in the chain
```

1. **The route.** `POST /v1/connections/{name}/calls` with `{action, input}`, scope `connectors:call` (which `*` covers). The input is checked against the action's schema as an agent's call is.
2. **Allowed by a person.** Each connection has a list of the actions the project's applications may call, empty at first, set by a person's session only (`PUT /v1/connections/{name}/application-actions`, `connection.application_actions_set`). An API key that leaks then reaches only what a person allowed. An action that needs approval is never callable this way: the application proposes it as an agent would, and a person decides.
3. **A grant per call.** The server grants the key's holder, `key:<id>`, the action's keys for one minute, asks the broker, and revokes the grant when the call ends. The broker refuses a call with no live grant, as for runs.
4. **Recorded and limited.** Each call is `connector.called` in the audit chain with the key as actor, the connection, the action and how it went, never its input or answer; the broker records `secret.used` as for runs. The connection's limits count application calls and agents' calls together.
5. **GitHub, built in.** A connector `github` with the key `github_token`, the settings `repo` (`owner/name`) and `api` (default `https://api.github.com`), the host `api.github.com`, and the actions the runtime library's client already has: `github.issues` (every issue, with its comments), `github.comment`, `github.edit_comment` and `github.set_state`. None is outside text an agent should trust; issue bodies are written by whoever can open an issue, so `github.issues` is `outside`. They may be given to agents too, as any connector's.

## Provider keys

1. **Kept in the store.** A connector `models` with no actions and one key per provider the project uses (`anthropic_api_key`, `deepseek_api_key`, `openai_api_key`), put and checked by a person on the Connectors page like any other. A key that is already another connector's, such as `deepseek_api_key` for web search, is the same key in the store: set once.
2. **Handed to one program.** `fella-broker run --project P --env AW_UPSTREAM_API_KEY=deepseek_api_key -- aw serve ...` reads the key and replaces itself with the program, the key only in that program's environment: never on a command line, a screen or a file, never through the socket. It records `secret.handed` with the program's name and the key's name. It refuses a key that is not one of the `models` connector's, so a parts file cannot hand out a Bluesky password this way. On a Mac the Keychain already allows `fella-broker`, so this asks no new question.
3. **Run by fella.** A parts file starts agent-workspace's service in front of a provider through `fella-broker run`, and the provider profile points at the service as today. The service holds the key in its memory, as it must to call the provider; nothing else does.

Later, the broker could be the service's upstream itself, adding the key to each request so no program but the broker ever holds it. That needs the broker to answer HTTP on a port agent-workspace reaches and to stream model replies, and is left for its own RFC.

## What is built

In this order, each with its tests: connections with the key rename; application calls; the GitHub connector; the `models` connector and `fella-broker run`.

Built on 2026-10-26, part 1, connections: the table `connections` (schema version 20), `GET`, `POST /v1/connections` and `DELETE /v1/connections/{name}` with keys and settings under `/v1/connections/{name}/...`, tools named `<connection>.<verb>` resolved against the project's connections, limits counted per connection, the client's methods, and the broker's one-time rename of keys (`secret.renamed`, no values). Decided in building: every connector's own connection exists in every project without a row, so the first connection needs no step and `DELETE` refuses it (its keys can be removed); a connector's name cannot be taken by another connection; a connection's setting stays `connectors:write` as before, only adding, removing and keys being a person's; the server role may delete a removed connection's rows and tools, the first delete it was given on the tool catalog.

Built on 2026-10-26, part 2, application calls: the scope `connectors:call`, `POST /v1/connections/{name}/calls`, `PUT /v1/connections/{name}/application-actions` (schema version 21), `connector.called` and `connection.application_actions_set` in the chain, and the client's `call_connection` and `set_application_actions`. Decided in building: the list holds the manifest's action names (`web.search`) whatever the connection is called, and `action` in a call is that name (the connection's tool name for it is taken too); a grant is revoked by its own id, not by holder, so two calls at once by one key do not end each other's; calls are counted for the limits from `connector.called` in the audit chain, since `tool_calls` belongs to runs, and past the limits the answer is `429` with the new error code `limit`; a removed connection's list is emptied, not deleted; an action that fails is `502` `broker` with the service's words, as for keys.

Built on 2026-10-26, part 3, the GitHub connector: `github` with the key `github_token`, the settings `repo` and `api`, the host `api.github.com` and the four actions, done by the broker with the `github` client, which now reads each issue's first 100 comments too. Decided in building: the runtime library had no broker actions for GitHub to match, so the shapes are new: `github.issues` answers `{issues: [GitHub's nodes]}` so `github::issue_from` reads each, `github.comment` and `github.edit_comment` answer `{id}`, `github.set_state` answers `{number, state}`; and a setting that says where a key is sent (`api`, and Bluesky's `pds`) is now a person's session only (`sends_key`), because with application calls an API key holding `connectors:write` and `connectors:call` could otherwise point the token at a server of its own. Setting Bluesky's `pds` by a key is the one thing that stopped working.

Built on 2026-10-26, part 4, provider keys: the `models` connector (no actions, the three keys), `fella-broker run --project ID --env VAR=secret [--env ...] -- program args...` and `secret.handed`, and a check of a provider key by listing its models. Decided in building: a key two connectors take is stored once, under the `models` connection (`connectors::key_connection`), so web search's `deepseek_api_key` is the project's one copy and the broker's rename moves the names the first parts gave it; `run` hands only the `models` connection's own keys, whatever connection a web search used; the check is of a named key (the broker's check request now carries `secret`, which also makes web's check try the key asked for rather than the first set); removing a connection leaves a shared provider key alone; `run` takes the broker's own variables, the database's address among them, out of the program's environment; and a key already under its new name is never overwritten by a rename (the old one stays for a person to settle, where part 1 removed it).

**Exit:** a project has two Bluesky connections, and an agent given one connection's tools cannot post from the other; an application reads a repository's issues through `POST /v1/connections/github/calls` with a key a person allowed, and a key not allowed is refused; agent-workspace's service runs on a provider key the broker handed it, with no other copy kept.

## Not in this RFC

- Signing in to a service on a person's behalf (OAuth).
- Connectors written by others.
- The broker as a model provider's upstream.

## Questions

Answered on 2026-10-26, each as recommended: tools per connection, one rule for key names with a one-time rename, application calls only for actions a person allowed, and provider keys handed by `fella-broker run`.

1. **Tools per connection** (`founder_bluesky.post`), or one tool with an `account` in its input? Recommended: per connection, so giving tools, guardrails, approvals and limits all keep working unchanged and an agent never sees an account it may not use.
2. **Key names** `<project id>-<connection>-<secret>` for every connection, with a one-time rename, or keep today's names for the first connection? Recommended: one rule for all, renamed once by the broker.
3. **Application calls** only for actions a person allowed, or any action the connector has with the scope alone? Recommended: allowed by a person, as keys are.
4. **Provider keys** handed by `fella-broker run` to the one program, or read through a pipe by a script as before? Recommended: `fella-broker run`, so the parts file names the key and nothing else ever reads it.
