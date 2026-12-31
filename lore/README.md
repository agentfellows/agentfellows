# agent-lore

Memory for agents: short records kept between runs, labelled by the trusted side, shared by scope and recalled by search. If your agents should remember what they learned last time, without trusting everything they read, agent-lore gives them a place to keep it.

**Status:** the five steps of [RFC 0001](docs/rfcs/0001-first-version.md) are built and tested: records, scopes, versions, recall, the memory pack with its log, tidying and promotion, on Postgres and SQLite; and the `agent-lore` program, an MCP server for agent harnesses and a command line. The HTTP API will be built once an adopter needs it. The API will change before v0.1.0, and agent-lore isn't published yet.

## Why

An agent run starts knowing nothing of the runs before it. Applications usually fix that in one of two ways, and each has a catch:

- **A growing transcript** pasted into every run: it costs more each time and buries what matters, and every token is paid for again on every run.
- **A memory service that rewrites itself with a model:** each write calls a model, results differ from model to model, and it is hard to say afterwards what an agent knew when it acted.

Both also share one weakness. An agent that read a web page or an email may have been handed instructions by whoever wrote it, and if it can write to its memory freely, one poisoned page can steer every later run.

## What it does

- **Short records, four kinds:** facts, lessons, preferences and episodes, at most 500 characters each.
- **The agent proposes; the application labels** ([ADR 0002](docs/decisions/0002-the-agent-proposes-the-application-labels.md)). The application decides the scope a record goes into and whether it is trusted. A record counts as untrusted unless the application says otherwise.
- **Scopes:** names the application chooses, such as `agent:researcher`, `team:support` or `org`. Every call names the scopes it reads; a record in any other scope isn't found.
- **Versions instead of edits in place,** so what a run was shown can be read later as it was. Forgetting removes the text and keeps only that the record existed; `Lore::forget_all` does it for everything in a scope, for when whoever it belongs to is gone.
- **No duplicates:** the same text, ignoring case and spacing, is found instead of written again.
- **Recall by full-text search** ([ADR 0004](docs/decisions/0004-full-text-search-first.md)), in English, with stemming, ranked by relevance; each record recalled is counted as used.
- **A memory pack for each run,** within a budget of tokens (600 by default): the thread's newest episodes, then the records that best fit the task, from every scope read or only those named in `relevant_from`, for an application that keeps a member's own notes elsewhere. Its text marks the pack as memory rather than instructions, and labels untrusted notes. Each pack is logged, so the application can say later exactly which version of which record a run was shown.
- **Shared memory by promotion:** `Lore::promote` copies a trusted record from an agent's scope into a wider one, such as its team's, linked back to the original and naming who promoted it. An untrusted record can't be promoted until a person marks it trusted, and neither can an episode. Who may promote into which scope is your application's rule. `Lore::similar` finds what other agents learned alike, to suggest sharing it.
- **Tidying,** `Lore::tidy` with a `Policy`: episodes not used for 30 days fade, beyond the newest 20 of each thread, and a scope keeps at most 1,000 records, the least used going first. `tidy_preview` lists what would go and forgets nothing. It is worth calling now and then, say daily.
- **Looking after memory by hand:** `find` searches without counting a record as used, so reading an agent's memory does not change what it is given; `relabel` changes only a record's trust label, as a new version that keeps who did it.
- **An MCP server,** `agent-lore mcp`, for any agent harness: `memory_remember`, `memory_recall` and `memory_forget`, with the scope, the scopes read and the trust label fixed by how the server was started, so the agent doesn't choose them. See [Using agent-lore from an agent harness](docs/harnesses.md).
- **A command line** for people and scripts: `remember`, `recall`, `find`, `list`, `get`, `revise`, `relabel`, `forget`, `versions`, `promote`, `similar`, `pack`, `pack-of`, `tidy`, `tidy-preview`, `export`, `migrate`. `agent-lore help` lists them.
- **Two stores** ([ADR 0003](docs/decisions/0003-two-stores-behind-one-trait.md)): Postgres, in your own transaction if you want, with row-level security as a second lock on scopes; or SQLite, one file and nothing to install.

## What it is not

- It isn't a vector database. Search by meaning will come as an optional plug-in.
- It isn't a knowledge graph.
- It doesn't decide what to remember. Nothing in agent-lore calls a model.

## Use it

From an agent harness, such as OpenCode or Claude Code:

```sh
cargo install --path .
claude mcp add lore -- agent-lore mcp --db ~/.agent-lore/memory.db --scope agent:me
```

From Rust:

```rust
use agent_lore::{Kind, Lore, Scope, SqliteStore, Trust, Write};

let lore = Lore::new(SqliteStore::open("memory.db")?);
let me = Scope::new("agent:researcher")?;

// After a review returned the agent's work:
lore.remember(&me, Write {
    trust: Trust::Trusted,
    ..Write::new(Kind::Lesson, "The supplier list is on the company's own site.")
}).await?;

// Before the next run:
let found = lore.recall(&[me], "which page to cite", 5).await?;
```

Before each run, you can give the agent a pack:

```rust
use agent_lore::PackRequest;

let pack = lore.pack(&[me.clone()], &PackRequest {
    thread: Some("ticket-42".into()),
    run: Some("run-17".into()),
    ..PackRequest::new("Find three suppliers for the new range")
}).await?;
task.push_str(&pack.text); // empty when there is nothing to give

// Later: what did run 17 know?
let logs = lore.pack_of(&[me], "run-17").await?;
```

On Postgres, install the schema in your migration step as the owning role, and then use the pool your application already runs with:

```rust
agent_lore::migrate(&mut owner_client).await?;
owner_client.batch_execute(&agent_lore::grant_sql("app_role")).await?;
// Or agent_lore::migrate_in(&tx) inside your own migration's transaction.

let lore = Lore::new(agent_lore::PgStore::new(pool));
```

To write in your own transaction, so that a record is kept if and only if your change commits, use `PgTx::new(&tx)`.

## Develop

```sh
git config core.hooksPath .githooks
docker compose up -d --wait   # Postgres on 127.0.0.1:5438, for the tests
cargo test
```

## License

Apache 2.0.
