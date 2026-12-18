# RFC 0070: Bring any connector

**Status:** Accepted, 2026-12-17; steps 1 and 3 built, step 2 begun; steps 4 and 5 withdrawn 2026-12-18 (see the end). Builds on [RFC 0013](0013-connectors-as-data.md) (connectors as data) and [RFC 0059](0059-growing-the-catalogue.md) (growing the catalogue).

## In one paragraph

A project can connect a service in three ways: a connector from the catalogue, a connector drafted from the service's API description, or the service's own MCP server. A fourth, an Activepieces piece, was built and withdrawn (see the end). Each runs under the same rules: the broker holds the key, every action has a level, a `public` action asks a person first, and answers carrying strangers' text are marked `outside`. This RFC adds three things: `fella connectors draft` finds an API description by the service's domain in the APIs.guru directory; a project keeps connectors of its own, drafted in the console and approved by an admin before any agent uses them; and an adaptor runs Activepieces pieces in a sandbox whose traffic passes through the broker, which puts the key in (withdrawn). It also sets how armory is described.

## Words used here

- **The catalogue** is the connectors that ship with armory, each reviewed by the maintainers and tested with recordings.
- **A project connector** is a connector a project keeps for itself, seen and used only there.
- **APIs.guru** is a public directory of API descriptions (OpenAPI) for thousands of services, under CC0, with an index that maps a service's domain to its description.
- **An Activepieces piece** is a small TypeScript program, published on npm under MIT, that signs in to one service and calls its actions. Activepieces has several hundred.
- **A stand-in token** is a value shaped like a key that a piece is given in place of the real one.

## Why

The catalogue has eleven connectors. RFC 0059 step 1 makes drafting one a command, but the maintainers still review each before it ships, so the catalogue grows by tens. A project that needs a service outside it waits.

Integration platforms list hundreds of services each. Most hold their customers' tokens in their own cloud, and their actions carry no levels and no marking of outside text. Armory's difference is the rules a connection runs under, which hold whoever wrote the connector. Bringing connectors from elsewhere under those rules gives a project the services it needs on the day it needs them.

## How others do it

| | Licence | Holds the key | Levels, asking first |
|---|---|---|---|
| Activepieces | MIT, except its enterprise folders | the piece, in its own process | no |
| Pipedream components | source available, no competing product | the component | no |
| Nango | Elastic 2.0 | its server | no |
| Composio, Arcade | MIT SDKs, closed runtimes | their cloud | per tool, by the vendor |

Only Activepieces' pieces and APIs.guru's descriptions are open for armory to use.

## How armory is described

> Armory: bring any connector, and your agent never holds the key. A connector from the catalogue, an API description or an MCP server runs with the key held by the broker, a level on every action, a person asked before public ones, and strangers' text marked before your agent reads it.

The armory README, the landing page's armory line and the Ecosystem menu card take this wording once this RFC is accepted.

## The design

```mermaid
flowchart LR
    cat["The catalogue<br/>reviewed by the maintainers"] --> conn["A connection"]
    guru["APIs.guru<br/>by domain"] --> draft["fella connectors draft"]
    own["The service's own<br/>API description"] --> draft
    draft --> proj["A project connector<br/>approved by an admin"]
    mcp["An official MCP server<br/>(RFC 0059 step 3)"] --> conn
    proj --> conn
    conn --> broker["fella-broker<br/>holds the key, levels, outside"]
```

### 1. Finding a description by domain

`fella connectors draft stripe.com` looks the domain up in the APIs.guru index (`https://api.apis.guru/v2/list.json`), takes the preferred version's OpenAPI 3 description in JSON, and drafts from it as RFC 0059 describes. An address or a file works as before.

- A domain with several APIs, such as `googleapis.com`, lists them and drafts none until `--api` names one.
- A description in APIs.guru carries the service's own terms. The draft's header comment names the description's address and its licence when the description gives one.
- The lookup is code that reads an index. No model is involved.

### 2. Project connectors

A project keeps connectors of its own beside the catalogue.

- **Adding one.** In the console, Connections, Add a service: a person types a domain or pastes an address. The server drafts the connector with armory's drafting code, as `fella connectors draft` does, and shows what it found: each action, its level, `public`, the hosts and the notes the draft printed.
- **Approving it.** An admin reads the draft, changes levels, marks `outside`, removes actions, and approves it. Until then no agent can be given it. Any change to an approved connector needs an admin's approval again.
- **Stored by the server,** per project, with the version an admin approved. A connector with a catalogue connector's name is refused.
- **The same checks.** `Manifest::check` and the recordings pass before a draft is shown, and every rule of RFC 0013 holds.
- **Into the catalogue.** A project connector never joins the catalogue by itself. The maintainers may draft the same service, review it and ship it; a project then moves to the catalogue's connector when it chooses.
- From the command line, `fella connectors add <description>` drafts and saves, and prints the same summary. Approving is the console's alone (see Step 3: built).

### 3. Activepieces pieces through an adaptor (withdrawn)

Withdrawn on 2026-12-18, after it was built; why is at the end. The design stays here as it was accepted.

A connector of kind `activepieces` names a piece and its actions, and gives each the rules a manifest gives any action.

```toml
[connector]
name = "slack_pieces"
kind = "activepieces"
piece = "@activepieces/piece-slack"
version = "0.9.3"
hosts = ["slack.com"]
provider = "slack"

[[action]]
name = "send_message"
piece_action = "send_channel_message"
level = "write"
public = true
```

- **Where it runs.** The broker starts the piece in a sandbox with Node, the piece at the pinned version and the Activepieces framework package. Nothing else of Activepieces runs.
- **The key.** The piece is given a stand-in token. The sandbox reaches the network only through the broker's proxy, which replaces the stand-in token with the connection's key on requests to the connector's hosts, and refuses every other host. The key never enters the sandbox.
- **Sign-in.** The connection's provider signs in and refreshes tokens, as for any connector. A piece that runs its own OAuth refresh is refused; the adaptor lists which pieces it runs.
- **Rules.** Levels, `public`, `outside` and answer cutting come from the manifest and are applied by the broker around the piece's answer, whatever the piece does.
- **Recordings.** The proxy sees every request, so a recording replays a piece's exchanges as it replays a connector's.
- **Drafting.** `fella connectors draft --piece @activepieces/piece-slack` reads the piece's action list and writes the manifest, with levels guessed as RFC 0059 guesses them. A person or an admin reviews it as any draft.
- **Credit.** The manifest names the piece, its version and its MIT licence. Pieces from Activepieces' enterprise folders are refused.

## What does not change

- The broker is the only program that reads a key or a token.
- An agent reaches only the hosts its connector lists.
- A destructive action starts Off; a `public` action asks first.
- Every connector, whatever its kind, passes `Manifest::check` and its recordings.

## Steps

1. The APIs.guru lookup in `fella connectors draft`, with `--api`, tested on a recorded index.
2. The maintainers draft and review the 30 services projects most ask for into the catalogue, each tried against RFC 0059's stand-in once it is built.
3. Project connectors: storage, the API, Add a service and approval in the console, `fella connectors add` and `approve`, a guide page.
4. The broker's proxy with stand-in tokens, tested first with an ordinary connector. Withdrawn.
5. The Activepieces adaptor, `fella connectors draft --piece`, tried on three pieces of different sign-ins. Withdrawn.
6. The new description in the README, the landing page and the Ecosystem menu.

## Exit criteria

1. `fella connectors draft <domain>` drafts a connector from APIs.guru that passes its checks.
2. A person adds a service in the console, an admin approves it, and an agent uses it in a run, with no release of armory.
3. An Activepieces piece sends a message through the adaptor, asking first, with the key absent from the sandbox's memory, files and environment. Withdrawn with step 5.
4. No step adds a place a key is held, or a way for an agent to reach a host its connector does not list.

## Decided

On 2026-12-17, each as recommended:

1. **Who adds a project connector.** Any member drafts one; an admin approves it.
2. **Node in the broker's sandboxes.** One Node image for pieces, started warm as RFC 0069 does. Withdrawn with step 5.
3. **Which 30 services.** A list the maintainers choose first, then those most asked for in Add a service once step 3 ships.

## Step 3: built

Built 2026-12-17 and 2026-12-18, all four parts:

1. **Storage, the API and the command line** (built). The table `project_connectors` keeps each version of a connector and its provider as armory's files, with its notes, source, digest, who saved it and who approved it. `/v1/project-connectors` lists, adds, reads, saves a new version, approves and removes. `fella connectors add`, `update`, `list` and `show`.
2. **Agents use an approved version** through the broker (built): its actions as tools, connections, grants and limits as for a catalogue connector.
3. **The console:** Add a service, and an admin's approval (built).
4. **A guide page** (built): Your own services, under Equip, with the command line, the console and the API.

What part 1 settled beyond section 2:

- **The command line drafts; the server keeps.** `fella connectors add` drafts with armory's library where it runs and sends the two files, so the server fetches no address a request names. Drafting in the console from a domain comes with step 1's lookup.
- **Approving is a person's alone.** An admin's passkey session from a recent sign-in approves, never an API key, as setting where a key is sent is a person's (a `sends_key` setting, adding a connection). So `fella connectors approve` is not built; an admin approves in the console.
- **An approval names the version's digest,** the SHA-256 of its two files, so an admin approves the files they read; a digest that differs is refused. The version is checked again when approved.
- **Each save is checked as any connector:** both files parse, the connector names its provider, `Manifest::check` finds nothing, every action has a request, and the recordings, which every version must carry, pass. A file is at most 512 KB.
- **Names** are those of connections, and none of the catalogue's, the project's connections' or its MCP servers'.
- **Removing** is an admin's passkey session's, and removes every version.

What part 2 settled:

- **A project's connector is looked up after the catalogue.** The broker and the server find a connector in the catalogue first, then the newest approved version of the project's own, read from the database for each call. Saving a new version changes nothing in use until it is approved.
- **An approved connector is a connection** named as it, as each catalogue connector is: its keys, settings, application actions, limits and tools work unchanged, and a person may add more connections of it.
- **Key sign-in only, for now.** Approving a connector whose provider signs in with OAuth 2 is refused: the broker finds a sign-in app by provider, and a project's own provider has none yet. A bearer token or a key in a header or the query works.
- **Removing** removes the keys of its own connection first, then its settings, application actions and tools, and is refused while connections of it a person added remain.
- **Tested end to end:** a connector drafted from a description, approved, given its key and the stand-in's address as a person would, is called by an application through the broker (RFC 0059's first exit criterion).

What part 3 settled:

- **The console drafts from a file, not an address.** A person chooses the OpenAPI description as a JSON file; `POST /v1/project-connectors/draft` drafts it with armory's code, checks it as a save would and keeps nothing. The server fetches no address a request names, as in part 1; a domain or an address typed in comes with step 1's lookup. A description is at most 16 MB, and notes past 200 are cut to what a save keeps.
- **Reviewing is reading the draft, changing is a new version.** The draft shows each action's level, whether it asks first and whether it reads outside text, the hosts its key goes to, the notes and the files. A person changes levels or marks, or removes an action, by editing the connector file on the service's page, saved as the next version; it waits for an admin again.
- **Approving in the console** is a button on a version newer than the one in use, shown to admins, which names the version's digest; the server asks for a recent sign-in.
- **A connection of a project's own service** links to the service's page, where its files and versions are.

## Step 1: built

Built 2026-12-18.

- **Looked up by provider.** APIs.guru answers each provider's APIs at `https://api.apis.guru/v2/{domain}.json`, a kilobyte for most domains, so the whole index is never read. armory's `directory` module reads the listing and chooses the API; `--api` names one of several by its service, such as `tasks` for `googleapis.com:tasks`.
- **Fetched from the directory only.** The chosen description is fetched only when its address is under the directory's own, and only in OpenAPI 3; one in Swagger 2 only is refused. A domain is checked as a domain before it becomes part of an address.
- **The header** of the connector file names the description's address, and its licence when the description gives one.
- **In the console too.** Add a service takes a domain beside a file. The server looks it up at the directory `FELLA_APIS_GURU_URL` sets, APIs.guru's by default and none with `off`, so it still fetches no address a request names.
- **Tried for real:** `stripe.com` drafted its customer reads (its writes send form bodies, which drafting leaves out), and `googleapis.com --api tasks` drafted Google Tasks with its licence.
- Tested on recorded listings served on this machine (`armory/tests/fixtures/apis-guru`).

## Step 2: in progress

The first six, built 2026-12-18: services a work desk asks for first, each drafted from its own API description and reviewed by hand to the catalogue's bar. Each is kept to a place a person chooses where the service has one, its answers of others' words marked as outside content, and what reaches people outside the project marked public.

| Connector | Kept to | Actions |
|---|---|---|
| `slack` | one channel | messages, thread, post, react, user |
| `asana` | one project, each task checked | tasks, task, create_task, update_task, comment, comments |
| `hubspot` | the private app's scopes | find_contacts, contact, create_contact, update_contact, add_note |
| `intercom` | one teammate replies as | conversations, conversation, reply, note, close, contact |
| `sentry` | one project, each issue checked | issues, issue, latest_event, set_status, assign |
| `sendgrid` | one verified sender | send, send_template, templates, bounces |

- **Their descriptions:** APIs.guru's for Slack, Asana and SendGrid; the services' own published ones for HubSpot, Intercom and Sentry, which APIs.guru lacks or keeps only in part.
- **Tried against the stand-in** made from each description: every request had the shape the description gives. What the stand-in refused, the description's own mistakes, such as HubSpot's search with every field required and SendGrid's template mail with a subject, matches what the services' documentation says.
- **One change to the format:** a path the manifest ends with `/` keeps it, as each of Sentry's paths does. A filled value is still never empty.
- **Left for later batches:** services that sign in with Basic auth or OAuth 2 only, or take form bodies, as Jira, Zendesk, Twilio and Stripe's writes do.

## Steps 4 and 5: withdrawn

Steps 4 and 5 were built and merged on 2026-12-18:
- the broker's proxy, a TLS proxy with a certificate authority of its own;
- the adaptor that ran a piece in macOS's sandbox with a stand-in token;
- the broker running pieces;
- `fella connectors draft --piece`.

They were removed the same day, before any release, for four reasons:

- **Pieces are code, and armory's connectors are data.** A piece builds its own requests. The proxy kept the listed hosts, HTTPS and the key's place, but the engine's own rules no longer applied. Those rules are paths encoded segment by segment, a request's shape checked against the manifest, and recordings for every connector, and pieces had to be exempted from recordings.
- **Armory stopped being small.** The proxy brought a TLS stack and a certificate authority into a library whose rules ask for few dependencies.
- **It could not be claimed.** No published piece was run end to end. Pieces ran on macOS alone, and a piece signed in with OAuth 2 was refused.
- **It added a way in that another covers.** MCP programs (RFC 0018) already run someone else's code in a sandbox with its keys held by the broker. Activepieces offers its pieces through an MCP server too (RFC 0059). So a project that wants a piece can reach it as an MCP server, under the same rules as any other.

What remains of this RFC:
- the APIs.guru lookup (step 1);
- the catalogue's growth (step 2);
- project connectors (step 3).

A connector is described as data, or it is an MCP server ([RFC 0071](0071-mcp-servers-signed-in-with-a-key.md) widens how one signs in). Reviving pieces would need a new RFC, with a published piece run end to end and pieces on Linux.
