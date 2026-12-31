# agentfellows-control-plane

This is the runtime of an agent system, as a Rust library an application builds on. It holds the records and rules that every system running AI agents for people needs, so each application doesn't have to write them again.

**Status:** these parts are built and tested: the audit log, the ledger, the tool call history, the outside services' clients, the secret stores, provider profiles, compute tiers, the server's own schema with its projects, API keys and people, the organisation, agents' settings, runs with labels and budgets, the tool gateway, approvals, connectors, notifications through agent-herald, wakes through agent-shift, escalation policies, agents' memory through agent-lore and the event webhook. The server, [`fella-server`](server/), comes with its broker `fella-broker` and its Rust client [`agentfellows-client`](client/), and follows [RFC 0001](docs/rfcs/0001-server-and-api.md), [RFC 0002](docs/rfcs/0002-connectors-and-the-broker.md), [RFC 0004](docs/rfcs/0004-escalation-policies.md) and [RFC 0005](docs/rfcs/0005-the-event-webhook.md). The API will still change before v0.1.0, and it isn't published yet.

## The audit log

`audit` keeps a tamper-evident record of who did what. It is one append-only hash chain for each company the application serves, and each chain belongs to an owner, its `company_id`, which may be a company, a team or a project.

- **Every event's hash** is SHA-256 over the previous event's hash and the event's canonical encoding, a JSON object with its fields in a fixed order. Changing, removing or reordering a past event breaks every hash after it, and `audit::verify` tells you which event and why.
- **In your transaction:** `audit::append(&tx, company_id, entry)` records an event in the same transaction as the change it describes, so both commit or neither does. Appends for one company are serialised by a transaction-level advisory lock, `hashtext('audit:' || company_id)`.
- **As Go writes it:** the encoding is byte for byte what Go's `encoding/json` and `time.RFC3339Nano` write (`gojson`), so chains that an earlier Go program wrote verify and continue. `tests/go-events.json` holds events such a program wrote.
- **Read back:** `list` pages a chain newest first. `search` narrows it by words in any field, by the area of an action (the part before its dot), by who acted and by since when. `areas` counts the events of each area.

The application's migrations create the table. Granting the application's role only `SELECT` and `INSERT` on it, and adding the trigger, means that not even the table's owner can rewrite history with ordinary statements:

```sql
CREATE TABLE audit_events (
    company_id  uuid NOT NULL,
    seq         bigint NOT NULL CHECK (seq > 0),
    occurred_at timestamptz NOT NULL,
    actor_kind  text NOT NULL,
    actor_id    text NOT NULL,
    action      text NOT NULL,
    target_kind text NOT NULL,
    target_id   text NOT NULL,
    data        text NOT NULL,  -- the exact JSON text hashed, so text and not jsonb
    prev_hash   bytea NOT NULL CHECK (length(prev_hash) = 32),
    hash        bytea NOT NULL CHECK (length(hash) = 32),
    PRIMARY KEY (company_id, seq)
);
```

`tests/schema.sql` holds the tables as the tests install them.

## The ledger

`ledger` keeps one row per metered model reply, copied from the agent session's record, with its model, tokens and cost in US dollars. `record` adds an entry once, however often it is copied (it is unique per run and event). A reply marked `notional`, which has no per-token bill behind it, such as a local model's, is kept and never counted as spend.

Spend is read in UTC. `spent_today` reads an agent's spend, `spent_this_month` the company's or one of its groups', `spent_between` any period, and `agent_totals` an agent's replies, tokens and cost, in all and for today. `department_id` is the group an agent belongs to, a department or a team, so a group's spend can be capped.

```sql
CREATE TABLE ledger_entries (
    company_id         uuid NOT NULL,
    session_id         text NOT NULL,
    seq                bigint NOT NULL,
    run_id             uuid NOT NULL,
    agent_id           uuid NOT NULL,
    department_id      uuid NOT NULL,
    model              text NOT NULL,
    input_tokens       bigint NOT NULL,
    output_tokens      bigint NOT NULL,
    cache_read_tokens  bigint NOT NULL,
    cache_write_tokens bigint NOT NULL,
    cost_usd           numeric(18, 9) NOT NULL,
    notional           boolean NOT NULL DEFAULT false,
    price_unknown      boolean NOT NULL DEFAULT false,
    occurred_at        timestamptz NOT NULL,
    PRIMARY KEY (run_id, seq)
);
```

Like the audit log, the ledger is evidence, so the application's role needs only `SELECT` and `INSERT` on it.

## A run's tool calls

`guardrails` keeps each run's tool calls as the history [agent-guard](../guard/) checks the next call against. `remember` adds a call that ran, with what it returned, or a call that a rule turned away (`refused_by`), so a loop can be counted. `history` reads a run's calls oldest first. The policy is the application's own `agent_guard::Policy`.

```sql
CREATE TABLE tool_calls (
    id         uuid PRIMARY KEY DEFAULT uuidv7(),  -- increasing, to order calls made at the same moment
    company_id uuid NOT NULL,
    run_id     uuid NOT NULL,
    tool       text NOT NULL,
    arguments  jsonb NOT NULL,
    result     jsonb,         -- NULL when the tool failed or was refused
    refused_by text,          -- the rule that refused it
    created_at timestamptz NOT NULL DEFAULT now()
);
```

## Outside services

These are clients for the services agents act on. The application runs them, and they never run inside an agent's sandbox. Each takes its key as an agent-coffer `Secret` at each call, and its errors never contain the key. The application reads its own settings and builds them:

- **`bluesky`:** an `Account` (a handle and its server) searches public posts, creates posts with a link or a quote, and checks an app password. It signs in for every call, so no session outlives the call, and its `Limiter` keeps sign-ins well below Bluesky's limits and spaces calls two seconds apart.
- **`web`:** `Web` searches through DeepSeek's or Anthropic's own web search or the Brave Search API (RFC 0012), and reads a page a search found. It doesn't reach any address inside the machine or the local network, which it checks on the address actually connected to, and it respects each site's `robots.txt`. `with_identity(user_agent, robots_agent)` names the reader, so sites can see which application is visiting.
- **`github`:** a `Repo` whose issues are work. It reads every issue in one GraphQL query, parents and "blocked by" included, and makes the few writes a sync needs (a comment, an edited comment, and an issue closed or reopened).

## Secrets, read by one program

`secrets` is where an application's keys are kept, with one rule: only one program reads them.

- **`SecretStore`:** the macOS login Keychain (`SecretStore::keychain(service)`, every secret in one item, so macOS asks about one item when the program is rebuilt), Google Cloud Secret Manager (`SecretStore::google(project)`, signed in as Google's own tools find it, never with a key file), or a file of `name = value` lines for tests and a first try. It lists names and never values. The Keychain and the file let the application take and remove keys, and Google's store does so only with its own tools.
- **`Sealed`:** the store every other program gives agent-coffer. It turns away every read and names the program that does read (`Sealed::new("my-broker")`), so a flaw anywhere else can't leak a key.

Running the broker, the one program given a `SecretStore`, as its own process means that on macOS the Keychain lets that program alone read without asking.

## Provider profiles and compute tiers

- **`profiles`:** a provider profile is an agent-workspace service and how to reach it. It has a name, its kind (`anthropic`, or `compatible` for any API like it), its address, the name of the environment variable holding its key, and which of the service's upstream profiles its runs use (`upstream`, agent-workspace RFC 0010: one service may front several providers, and empty means the service's default). A profile may name several sandbox hosts (`hosts`, RFC 0062), with its address as the first, and `client_at` makes a client for one of them. Its `models` are the ones to offer an agent, the first for a new agent; an agent may name any other. The key itself is never stored. `Store::create` checks each part and records `provider_profile.created` in the audit log. `Store::change` changes a profile in place, as when a project's providers move to one service, and records `provider_profile.changed` with the parts that changed. `client` makes an agent-workspace client for a profile, with the key read through the application's lookup, and a run's session names the profile's upstream.
- **`tiers`:** compute is chosen per task, and each agent doesn't carry its own. Each company maps a tier, from T0 (a small local model) to T5 (a premium model with extended thinking), to a model, the profile serving it and the harness it runs best in (`HARNESSES`). `Store::set` checks that the profile is the company's and records `tier.set`. `set_in`, `list_in` and the profiles' `create_in`, `change_in` and `list_in` do the same inside the caller's transaction, so a settings document can be applied in one. The application's own rule caps the tier an agent may use.

```sql
CREATE TABLE provider_profiles (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    company_id      uuid NOT NULL,
    name            text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 60),
    kind            text NOT NULL CHECK (kind IN ('anthropic', 'compatible')),
    -- An address, or pool:hetzner for the server's pool of hosts (RFC 0062).
    service_url     text NOT NULL CHECK (service_url ~ '^https?://' OR service_url = 'pool:hetzner'),
    key_env         text NOT NULL CHECK (key_env ~ '^[A-Z_][A-Z0-9_]*$'),
    -- The upstream profile inside the service its runs use (agent-workspace
    -- RFC 0010); empty for the service's default.
    upstream        text NOT NULL DEFAULT '' CHECK (upstream ~ '^[A-Za-z0-9_-]{0,64}$'),
    -- Its sandbox hosts after service_url, the first (RFC 0062).
    more_hosts      text[] NOT NULL DEFAULT '{}',
    -- The models to offer an agent, the first one for a new agent.
    models          text[] NOT NULL DEFAULT '{}',
    created_at      timestamptz NOT NULL DEFAULT now(),
    created_by_kind text NOT NULL,
    created_by_id   text NOT NULL
);
CREATE UNIQUE INDEX provider_profiles_name_per_company ON provider_profiles (company_id, lower(name));

CREATE TABLE compute_tiers (
    company_id uuid NOT NULL,
    tier       smallint NOT NULL CHECK (tier BETWEEN 0 AND 5),
    model      text NOT NULL,
    profile_id uuid NOT NULL REFERENCES provider_profiles (id),
    harness    text NOT NULL,
    thinking   boolean NOT NULL DEFAULT false,  -- recorded; not yet passed to the model
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (company_id, tier)
);
```

## The server's own tables

`schema` installs the schema `agent_runtime`: projects, API keys and the server's audit chain, by the rules of the repository's [ADR 0001](../docs/decisions/0001-schemas-only-add.md). You can run `migrate` or `migrate_in(&tx)` in your own transaction, use `migration_sql()` for a migration tool, and `grant_sql(role)` for the role the server runs as, which reads, adds and revokes but never deletes, and only adds to the audit chain. Connect with `search_path` set to `agent_runtime` (`schema::SEARCH_PATH`), so the audit module, which names its table without a schema, finds this one. `check_search_path` turns away a connection where it wouldn't.

`keys` makes projects and API keys, each change a function over the caller's transaction. A key is `af_` and 32 random bytes, shown once when it is made. Only its SHA-256 hash is kept, with a prefix to tell keys apart. Each key carries scopes (`keys::SCOPES`: `project:read`, `keys:read`, `keys:write`, `audit:read` so far), `verify` finds the key a request presents, and revoking takes effect at once. `project.created`, `key.created` and `key.revoked` are in the project's audit chain.

## The organisation

`org` doesn't name any level, role or department, because the application defines its own.

- **Grades** are records the application defines. A grade has a slug and a name of its own, a level (an order, where higher is more senior), and the limits that go with it: the highest compute tier, the models allowed (names, or prefixes ending in `*`), a default model, the most a member may hold a day, the tools allowed, and the kinds of approval it may decide. `Grade::allows_model` and `allows_tool` are what other checks read.
- **Roles** are records too. A role says what a member does, and the tools and settings an agent in it starts with.
- **Groups** hold members, with an optional parent group and a lead.
- **Members** are a person of the project or an agent, each with a group, a role, a grade and the member they answer to.

Every change takes the project's organisation lock and checks the rules over the whole tree before it returns: every reference is the project's own, no one answers to themself through others, no group is inside itself, and a group's lead is a member of it. A change that breaks a rule is turned away with every problem it causes, and is undone along with the caller's transaction.

## Agents

`agents` keeps an agent member's settings as numbered revisions: its instructions, the model it runs on (a compute tier, or a provider profile and a model), its harness, its daily budget, a run's time limit, its runs a day, its tools and the hosts it may reach. Each change is a new revision, recorded as `agent.revised`, and `restore` makes an earlier one the next.

Settings are checked against what the project holds and the agent's grade, and no list is written here. Each tool must be in the project's catalog (`add_tool`; connector, webhook or library tools, where tools reaching outside are given only when named), the profile or tier must be the project's, and the grade's tier, models, daily budget and tools must allow them. With no tools given, an agent starts with its role's. Every problem is listed at once.

The server's schema has its own `provider_profiles` and `compute_tiers`, in the shape the `profiles` and `tiers` modules write.

## Idempotency keys

`idempotency` keeps a creating request's key, a fingerprint of the request and its answer, in the transaction that did the work. `begin` gives a retry the first answer (waiting on a request that is still at work with the same key) and `finish` keeps the answer. The same key with a different request is turned away.

## Runs and holds

`runs` records a run when it is asked for and checks every hold before anything starts, in a fixed order. The first hold that applies becomes the run's reason, a sentence a person can read. The holds are: the agent paused or retired, the kill switch, the project updating, the agent's group or a group above it paused, the agent's runs for today, its money for today, every budget it counts against, and its settings checked again against its grade as it is now. A run that passes waits as `queued` for its session, and a held one ends as `blocked` with its reason. Either way it is in the audit chain.

A run carries labels the application gives it, such as `story:42`, and may spend what is left of its agent's day and of each of its budgets, whichever is least. Around runs there are three more parts:

- `budgets` holds what the project, a group (with its subgroups), a member or a label may spend in a UTC day, week or month, counted from the ledger.
- `insights` adds up a project's last days by UTC day and agent: spend (notional costs left out, as budgets leave them out), runs by outcome, run times and decided approvals, for a page's charts.
- `org::set_status` pauses, resumes, retires or reinstates a member. Retiring ends its lead of any group and stops its runs, and a retired member comes back only as active (RFC 0049).

A hold is data: `stop_all` (the kill switch, which also stops every run not yet ended in the same transaction), `draining` (an update) or `paused` (one group and those inside it). Each is set and cleared on the record. `stop` ends one run and leaves its agent as it is.

## Sessions

`sessions` runs a queued run in agent-workspace, in three steps:

- `claim` takes queued runs, and two servers never take the same one.
- `start` makes the session, with the run's manifest and prompt, and the run's id as the session's idempotency key, so a start repeated after a crash makes no second session. The manifest holds the run's harness, model and time limit (the run's own when it was asked for with one, RFC 0039), its budget, no network except the agent's hosts, and its agent's skills. Each skill comes from the project's skill library when the library holds it (RFC 0052), and otherwise from `Skills/` in the project's files (RFC 0040).
- `step` copies new events, putting each metered reply into the ledger once, in the transaction that moves the run's place. It revokes the session of a run stopped here, and when the session ends it keeps the agent's answer and ends the run as `done`, `budget_exceeded`, `cancelled`, `timed_out` (when it ran out of time), `failed`, or `interrupted` (when agent-workspace no longer knows it).

`canvases` lets an agent answer with a canvas instead of long text (RFC 0074). An agent whose settings have `canvas: on` (saved as the catalog's name, `results/v2`, with the revision) is given the tool `show`, which the server serves itself as it serves `subagent_run`, and the catalog's instructions in its prompt right after its own. Every call is checked in Rust against the catalog's schema and rules (`canvas`): a call that fails is answered with what to fix and nothing is kept; a second failure in a row is kept as the agent's own words in plain text, marked `fallback`. A canvas is kept with its run with the A2UI messages and the text form made that day, and a question on it (a `Decision` or a `Confirm`) is listed by itself. A run keeps at most 20 canvases and 1 MB of them, a call is at most 256 KB, and a subagent is not given `show`. A run's AG-UI events carry each canvas as a `canvas` event in the place of its `show` call, and `GET /v1/runs/{id}/canvases` and `/{n}` read them (`runs:read`, not for a viewer). A conversation's next run is given the canvas's text with its earlier exchanges. A person's choice is `PUT /v1/runs/{id}/canvases/{n}/answers/{block}` (`runs:answer`, its own scope, or a person's session; not an approval, so it releases nothing). `canvases::answer` checks it with `canvas::choice_message` against the canvas as it was kept, keeps it once in `canvas_answers` under the run's row lock (a repeat is the first answer again, a different one is refused, a stopped run's canvas is closed), appends `canvas.answered` without the note's words and wakes the agent with `runs::go_on` once for the answer, now when the run has ended and, when it is still going, from `runs::end`. Each answer is a `canvas_answer` event after its canvas.

`warm` keeps a run's sandbox after it ends, for the next run of the same agent in the same thread (RFC 0069). A thread is a conversation, the runs with the same `thread:` label, or, with `warm_for: ["trees"]`, a lead's runs on its lane. The agent's `warm` setting gives the minutes of quiet: 5 when absent, at most 30, and 0 for none. After a run that completed, the session is made warm (agent-workspace's RFC 0032) and waits idle.

A run of the same agent, thread and settings revision, with the same harness, model, profile, own tools and own skills, takes the sandbox as the session's next turn. The harness starts again there with the run's own prompt, tokens, budget and time limit, and finds the files the earlier run left. The run records `warm_from`, and its events, output and cost are its turn's alone. A run in a sandbox where an earlier run read outside content is treated as having read some (RFC 0050).

A warm sandbox ends when any of these happens: its quiet minutes or its 60-minute life run out, its agent's settings change or the agent is retired, the kill switch is set, a run needs its place on a pool host or the machine's memory is short, the project's `max_warm` (4 by default) is passed, a newer one of the same thread is kept, a person ends it, agent-workspace turns a run in it away, or a run in it doesn't complete. Each is in the audit chain as `sandbox.kept`, `sandbox.reused` and `sandbox.ended` with its reason, and the worker tells agent-workspace of each end.

## The tool gateway

`gateway` is where every tool call of a run goes. An agent with tools gets the gateway in its session's manifest, with a token made for its run (`ft_...`, kept only as its hash, and turned away once the run ends). agent-workspace keeps the token outside the sandbox and adds it to each call with the session's id.

A call is checked three times before anything runs:

1. The tool must be one the agent's settings gave it at the run's revision.
2. Its arguments must fit the tool's `input_schema`.
3. The project's guardrail policy (agent-guard's rules, `set_policy`) must allow it against the run's earlier calls. A rule with `stop_after` that has turned away that many calls ends the run as `guardrail`.

**Webhook tools.** An allowed webhook tool is posted to its `url` with the call, signed in `Fella-Signature` with the project's webhook secret (`sign`; the application checks it with `verify`), and its JSON answer goes to the agent.

**Connector actions.** A connector action (`kind: connector`, RFC 0002) is done by the broker, the one program that reads keys, through `broker::Client`. It runs on the grant its run got when it started, within its connector's limits and the project's own on the connection (`upkeep`, RFC 0016: 50 calls a run and 500 a day until a person sets others). A call past the limits is turned away as `connector-limits`. When the broker answers a call with "sign in again", the gateway records the connection's sign-in as lapsed and tells the project's people once. A call that works clears the record.

**Commands in the sandbox.** A command the agent is about to run in its sandbox is decided with `gateway::decide_command` (RFC 0066). A harness's hook reaches it through the MCP door's method `agent-workspace/check_command` (agent-workspace's RFC 0027), and reports what an allowed command printed with `agent-workspace/command_ran`. The decision follows the call rules of the project's policy, then its command rules and agent-guard's defaults after them (a project replaces a default by reusing its id). Three kinds of command wait for a person: one that no rule decides, one left to a judge, and, after outside content, one that would run. Each is recorded as a call of `shell`.

**The judge.** A command a rule leaves to a judge (`judge_command`) is put to the project's judge when it has one and the run read nothing from outside. The connection `judge` says where the judge is and how it is reached: `way` (`openai`, `anthropic` or `api`), `url`, `model`, and `provider_key` to use a model provider's key in place of its own `api_key`. Every one of these settings is a person's to set. The broker asks the judge (`broker::Client::judge`) with the scripts the hook sent, so the judge's key never reaches the server. A verdict of `safe` lets the command run. `risky` or `unclear` waits for a person with the judge's reason, and a judge that couldn't decide leaves the command to a person. A verdict is kept in `judged` by the digest of the judge's settings, the command, its folder and the scripts, and the judge's answer and the scripts' digests are kept with the command.

**Waiting commands.** A command that waits is an approval of `shell` (`proposals::create_for_command`), held for 10 minutes or the run's time left. The people who may decide it are told at once, as urgent. `gateway::hold_command` holds the hook's answer until the approval is decided. If it is approved, its call is marked allowed and it runs. If it is declined or not decided in time (`proposals::expire_one`), it is turned away with the reason.

**The record.** Every call is in the audit chain as `tool.called` by the agent, with its size and its arguments' digest (`arguments_sha256`, SHA-256 of the arguments as `jsonb` text), and never the arguments themselves. The calls the guardrails checked are in `tool_calls`, the history they count, where `encode(sha256(convert_to(arguments::text, 'UTF8')), 'hex')` gives the chain's digest again.

## Connectors

`connectors` holds the built-in connectors' manifests, as data: the keys each needs, the hosts it reaches, its actions with their JSON Schemas (and which of them read text from outside or need approval), and its limits per project.

- **Adding an action:** a project adds an action to its catalog by name. `add_tool` takes its description, schema and `outside` from the manifest, and lets the project make the action need approval, and can't make it need less.
- **Connections** (RFC 0009): a project sets a connector up as one or more connections. The first is named as the connector and always exists. A person adds the others (`add_connection`, `remove_connection`), each with its own keys and settings, and its actions are tools named `<connection>.<verb>`. `resolve` finds the connection, connector and action a tool name means. A key's name in the store is the project's id, the connection's name and the manifest's name (`secret_name`).
- **Grants:** `grant_run` gives a starting run an agent-coffer grant for each key its connector tools need, with holder `run:<id>`, for its time limit and at most an hour. `revoke_ended` revokes the grants of every run that has ended, however it ended. An approved approval gets a grant of its own for five minutes (`grant_proposal`). `over_limits` counts the project's calls of a connection's actions that ran in the last minute and day.
- **Application calls** (RFC 0009): an application calls an allowed action with `call`. The allowed actions are the ones a person listed for applications (`set_application_actions`), and never one that needs approval. The call runs on a one-minute grant to the caller, revoked when it ends, and is recorded as `connector.called`.
- **Keys and settings:** a connector may take any one of several keys (`one_key`, where the first one set is used), settings that aren't secrets (`settings_of`, `set_settings`), and actions that use no key (`uses_key`, which need no grant). A setting marked `sends_key`, which says where a connection's key is sent, is a person's to set.
- **The connectors:**
  - `web`: `web.search` through DeepSeek, Anthropic or Brave, using a model provider's key first unless the setting `engine` names one (RFC 0012), and `web.fetch`.
  - `bluesky`: `bluesky.search` and `bluesky.post`, which needs approval.
  - `models`: no actions, and a key for each model provider. `key_connection` keeps a key that another connector takes too under it.
  - `github`: `github.issues`, `github.comment`, `github.edit_comment`, `github.set_state` and `github.releases`, with the key `github_token`, the settings `repo` and `api`, through the `github` client.

`project_connectors` keeps a project's own connectors (RFC 0070). A connector and its provider are armory's files, such as `fella connectors draft` writes.

- **Saving:** each save is a version that never changes (`save`). It is checked as any connector is (the files parse, `Manifest::check` finds nothing, the recordings pass) and recorded as `project_connector.saved`.
- **Approving:** `approve` makes a version the one in use, named by its digest and recorded as `project_connector.approved`. Approving says where a key may be sent, so the server accepts it only from an admin's passkey session with a recent sign-in. A newer version waits for its own approval while the approved one stays in use.
- **Using:** the approved version is a connection named as the connector, found after the catalogue's (`connectors::find_in`). Its actions are tools that agents and applications call through the broker, with keys, settings, grants and limits as for any connector. A connector that signs in with OAuth 2 isn't accepted at approval for now.
- **Drafting:** `draft` drafts a connector from an OpenAPI description a request carries, or from a service's domain looked up in a directory the caller gives (APIs.guru's for `fella-server`, `FELLA_APIS_GURU_URL`), as `fella connectors draft` does. It checks the draft, cuts its notes to what a save keeps, and keeps nothing.
- **Removing:** `remove` is turned away while connections of it that a person added remain. Otherwise it removes its own connection's settings and tools, and the server removes its keys first.

## Approvals

`settings` is a project's settings as one document (RFC 0024):

- `read` gathers each section from its own module: wake settings, escalation, the guardrail policy, memory, profiles and tiers by name, connections (with the keys they need named, and never their values), how each tool is decided, and the reading person's notification times.
- `dry_run` says what a document would change, as JSON pointers, merging lists of named things so that what the document leaves out is kept.
- `digest` is the SHA-256 a passkey signs for applying chosen sections.
- `apply` changes the sections through each module's own function in the caller's transaction, recorded once as `settings.imported`.

`proposals` keeps a call of a tool marked `needs_approval`, which is an approval in `/v1`. The gateway doesn't do the call. It records the call in the transaction that records the call itself, together with whether the run had read anything from outside first (a call that ran of an `outside` tool), and tells the agent that the call waits.

A person decides it with `decide`, which the server calls only after that person's passkey has signed this decision for this approval. A person whose member has a grade may decide only the tools its `may_decide` names (`*` for all), and a person with no grade may decide any. `carry_out` then posts an approved webhook tool the call, once, with the approval's id and who approved it, and keeps its answer. `unfinished` finds the ones a stopped server left undone, and `expire` ends the pending ones past the tool's `approval_hours` (48 by default).

Each step is in the audit chain: `approval.made` by the agent, `approval.approved` or `approval.declined` by the person, and `approval.done` and `approval.expired` by the server (`proposal.*` in records made before 0.2.0).

## Developing

```sh
docker compose up -d --wait    # Postgres for the tests, on 127.0.0.1:5439
cargo test -p agentfellows-control-plane
```

To point the tests at another server, set `AGENTFELLOWS_CONTROL_PLANE_TEST_DATABASE_URL`.

## License

Apache 2.0. See [LICENSE](LICENSE).
