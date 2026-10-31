# RFC 0012: Web search with the model provider's key

**Status:** Accepted, 2026-10-31. Built.

## Summary

The `web` connector searches with DeepSeek's or Anthropic's own web search, with the key the project's models already use, before Brave Search. A setting, `engine`, chooses one instead. A project whose models are local needs a key for search; one with a model provider's key needs nothing more.

## Why

`web.search` took the first key set of Brave's and DeepSeek's, Brave first. A project on Anthropic's models had no search until it found a second key, and a project with both keys set could not choose.

## What changes

| Engine | Key | How it searches |
|---|---|---|
| `deepseek` | `deepseek_api_key` | A short turn on `deepseek-v4-flash` calling DeepSeek's web search once |
| `anthropic` | `anthropic_api_key` | The same turn on `claude-haiku-5-5`, with Anthropic's web search (`web_search_20250305`); searches are billed by Anthropic |
| `brave` | `brave_search_api_key` | Brave Search's API |

- **The order of `secrets`** is `deepseek_api_key`, `anthropic_api_key`, `brave_search_api_key`, so `auto` takes a model provider's key before Brave's. Before, Brave came first.
- **The setting `engine`:** `auto` (the default), `deepseek`, `anthropic` or `brave`. A named engine whose key is not set searches nothing, and says which key is missing. It is not `sends_key`: it chooses which of the project's keys is used, each only with its own service.
- **Anthropic's key is kept once,** as the `models` connector's (`key_connection`), as DeepSeek's already was.
- **Grants** are unchanged: a run is granted every key of the connector, and the broker redeems the one it uses.

## Not now

OpenAI's search takes another format. A search engine on the machine with no key was considered and not taken: public engines block it, and it searches from the person's own address.
