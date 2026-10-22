# ADR 0004: Full-text search first; embeddings and graphs optional

- **Status:** Accepted
- **Date:** 2026-10-20

## Context

Records are recalled by how well they fit a task. Three ways are common: full-text search, search by meaning with embeddings, and graphs of entities extracted from the text.

- **Full-text search** is free, exact and explainable: one can see which words matched. It matches words, not meaning: "the official site" does not find "the company's own page".
- **Embeddings** match meaning, but need an embedding model on every write and every query, so a provider, a cost, and results that are hard to explain.
- **Graphs** answer questions such as who reports to whom now, but every write needs a model to extract entities, which costs time and money, gives different results from different models, and lets a page an agent read plant facts in the graph's structure, where a trust label is hard to keep.

## Decision

We will recall by full-text search: Postgres's `tsvector` with `websearch_to_tsquery` and `ts_rank`, and SQLite's FTS5 with `bm25`, both stemming English. Any word of a query may match; records matching more words, or rarer ones, rank higher.

Embeddings will be an optional `Embedder` plug-in, used only when the application gives one, stored with pgvector or sqlite-vec beside full-text search. Links between records (one replaces another) are kept in plain columns; a graph built from records can come later as an optional extractor.

## Consequences

- agent-lore calls no model by default and costs nothing to run beyond its database.
- Recall misses records that say the same thing in other words. The `Embedder` is the answer when that is measured to matter.
- Search is in English for now; another language is a setting to add when an adopter needs it.
