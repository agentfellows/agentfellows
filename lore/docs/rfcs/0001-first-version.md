# RFC 0001: The first version

- **Status:** Accepted on 2026-10-20; built
- **Date:** 2026-10-20

## Summary

The smallest agent-lore an application can depend on for its agents' memory: short records labelled by the trusted side, kept in scopes, versioned, recalled by full-text search; a memory pack for each run within a budget of tokens, logged so the application can say later what an agent was shown; promotion of a record into a shared scope; and three ways in: a Rust library, an MCP server, and a command line with an HTTP API.

## What memory must do

- **Follow a conversation.** A follow-up ("drop the second one and find another like the first") needs the runs before it.
- **Keep what was learned.** A researcher corrected for citing aggregators should cite the company's own page next time without being told again.
- **Share what a team learned.** A rule every agent of a team must follow should not be learned by each one alone.
- **Stay cheap.** Every token of memory is paid on every run, and small local models are slow with long prompts. A run gets a few records chosen for its task, never an agent's whole history.
- **Never be a way in.** A page an agent read may carry instructions; what it remembers from that page stays labelled untrusted, and never spreads to other agents unread.
- **Answer for itself.** Asked what an agent knew when it acted, the application can say exactly, record by record.

## Memory and the model's context

The context is what the model sees in one run, and it is gone when the run ends. Memory is the records kept outside the run, across runs. The pack is the bridge: before a run, a few records are copied into its context, marked as memory and not as orders.

```mermaid
flowchart LR
  subgraph Before["Before a run"]
    T["The task"] --> P["pack(scopes, task, thread, budget)"]
    P --> M["Memory pack: a few records, labelled"]
    P --> L["Pack log: which record versions, for which run"]
  end
  subgraph During["During the run"]
    R1["memory_recall(query)"]
    R2["memory_remember(text, kind)"]
    R3["memory_forget(id)"]
  end
  subgraph After["After the run"]
    E["An episode, written by the application"]
  end
  M --> During --> After
```

## Records

| Field | Meaning |
|---|---|
| `scope` | Whose memory it is: a string the application chooses, such as `agent:researcher`, `team:support` or `org` |
| `kind` | `fact`, `lesson`, `preference` or `episode` |
| `text` | At most 500 characters |
| `thread` | For an episode, the conversation or piece of work it belongs to |
| `source` | The run that wrote it, as the application names runs |
| `trust` | `trusted` or `untrusted`, set by the application ([ADR 0002](../decisions/0002-the-agent-proposes-the-application-labels.md)) |
| `version`, `replaced_by` | A change writes a new version and keeps the old; a record may replace another, which is then no longer recalled |
| `created_at`, `last_used_at`, `uses` | For ranking and tidying |

The kinds are the usual split of agent memory: semantic (facts), procedural (lessons), episodic (episodes), with preferences apart because they are about people, not the world.

A record with the same text as one already in its scope, ignoring case and spacing, is found instead of written. Forgetting removes the text of the record and of every version, and keeps only that it existed, when, and who forgot it.

## Scopes and promotion

A record belongs to one scope; a reader is given the scopes it may read. agent-lore gives scopes no meaning. Agents write only into the scope the application gives them. A record reaches a wider scope only by `promote`, which copies it there with a link back to the original, the name of who promoted it, and a refusal if the record is untrusted. Who may promote into which scope is the application's rule. `similar` finds records in other scopes that say nearly the same thing, so an application can suggest a promotion.

## The pack

Before a run, the application asks for a pack: records from the run's scopes that fit its task, within a budget of tokens (600 by default):

1. **The thread's recent episodes,** newest first, up to half the budget.
2. **The most relevant records of any kind and readable scope,** for the rest, ranked by full-text relevance, how recently and how often each was used, lessons and preferences ahead of facts at equal relevance, and the narrower scope ahead of the wider.

Up to half the budget goes to the thread's episodes, stopping at the first that does not fit; the rest is filled in rank order, skipping a record too long for what is left. The weights are 0.6 for relevance (by search position), 0.15 for recency (halving every 30 days without use), 0.1 for use (rising with the first few uses), 0.1 for kind (lessons and preferences 1, facts 0.5, episodes 0) and 0.05 for scope (the first scope given is the narrowest). Facts and episodes enter the second part only by matching the task; lessons and preferences may enter without matching, since they are how to do any work. Common English words are dropped from the task before searching, as Postgres does and SQLite does not.

The pack is returned as records and as text under a heading that marks it as memory, not instructions, with untrusted records labelled, and says whether it holds any untrusted record, so an application with guardrails can treat the run as having read outside content. Token counts come from the `Tokens` plug-in. Every pack is logged with its run, its scopes, the record ids and versions it held, its size and the SHA-256 of its text; the text itself is not kept, so forgetting a record leaves no copy in the log. `pack_of(run)` returns a run's packs to a caller given every scope they were drawn from. Packed and recalled records have their use counted.

## Keeping it tidy

- An episode not used for 30 days, beyond the newest 20 of its thread, is forgotten.
- Each scope keeps at most 1,000 records by default; past it, the least used and oldest go first.
- `tidy` with a dry run lists what would go. The limits are a `Policy` the application sets.

## Three ways in

1. **The Rust library:** `Lore::new(store)`, with `remember`, `recall`, `list`, `get`, `revise`, `forget`, `versions`, then `pack`, `pack_of`, `promote`, `similar`, `tidy`. On Postgres, `PgTx` writes in the application's own transaction.
2. **An MCP server,** `agent-lore mcp`: `memory_remember`, `memory_recall` and `memory_forget` for any agent harness. The scope written to, the scopes read and the trust label come from the server's configuration, never from the agent.
3. **A command line and an HTTP API,** for applications in other languages and for people looking after memory by hand.

## Stores and plug-ins

Postgres, with row-level security, and SQLite, behind one `Store` trait ([ADR 0003](../decisions/0003-two-stores-behind-one-trait.md)). Optional plug-ins: `Tokens`, to count tokens with the application's own tokenizer (the default is characters divided by four), and `Embedder`, for search by meaning ([ADR 0004](../decisions/0004-full-text-search-first.md)).

## Order of building

1. **The library:** records, scopes, versions, `remember`, `recall`, `list`, `get`, `revise`, `forget`, `versions`, on Postgres with row-level security and on SQLite, with full-text search and isolation tests. **Built on 2026-10-20.**
2. **The pack:** budget, the two parts, ranking, the pack log and `pack_of`. **Built on 2026-10-20.**
3. **The MCP server and the command line,** with scope and trust fixed by configuration. **Built on 2026-10-20,** the HTTP API left for when an adopter needs it; checked with OpenCode ([Using agent-lore from an agent harness](../harnesses.md)).
4. **Tidying.** **Built on 2026-10-20:** `tidy` and `tidy_preview` (the RFC's dry run) with a `Policy`, deciding in plain Rust over the scope's active records so both stores choose alike, and forgetting as `forget` does; replaced records are history and not counted. With it, for people looking after memory: `find`, a search that counts nothing as used, and `relabel`, which changes only the trust label.
5. **Shared memory:** `promote` and `similar`. **Built on 2026-10-20:** `promote` copies an active, trusted record into another scope as a new trusted record with `promoted_from` and `promoted_by` (schema version 4 on Postgres, 3 on SQLite), or returns the one already saying it there; it also refuses an episode, which is what happened in one run, so what spreads is what was learned from it; `similar` searches other scopes with the record's own words.

## Exit criteria

- An example in this repository runs an agent harness through `agent-lore mcp` on SQLite with no Postgres, and the agent's second run recalls what its first remembered.
- The isolation tests pass on both stores, including a query written without its scope filter, which row-level security stops on Postgres.
- No pack exceeds its budget, and `pack_of` returns the version of each record a run was shown, even after the record was revised; a record forgotten since shows that it was there and no more, and the hash of the pack's text still identifies it.
- An untrusted record cannot be promoted.
