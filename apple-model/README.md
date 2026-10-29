# fella-apple-model

Serves Apple's on-device language model as an OpenAI-compatible and an Anthropic-compatible API, so any client that speaks Chat Completions or Messages (an agent harness, a gateway, `curl`) can use it. The model runs on the Mac: no network, no key, no cost.

It needs macOS 26 or later, Apple silicon, and Apple Intelligence turned on in System Settings.

This is the one Swift program in a repository that is otherwise Rust first. Apple's FoundationModels framework has no other API, so there is no Rust alternative. It uses the Swift standard library, Foundation, Network and FoundationModels only, no packages.

## Build

Command Line Tools are enough; Xcode is not needed.

```sh
./build.sh        # writes bin/fella-apple-model
```

## Run

```sh
bin/fella-apple-model check
# {"available":true,"context_size":4096,"reason":""}   (exit 0; exit 1 when unavailable, with the reason)

bin/fella-apple-model serve --addr 127.0.0.1:11435
```

`serve` listens on loopback only and refuses any other peer or Host header. `--addr` accepts a loopback address or a bare port.

## API

- `GET /health`
- `GET /v1/models`: one model, `apple-on-device`.
- `POST /v1/chat/completions`: `messages` (system, user, assistant, tool; assistant `tool_calls`), `tools`, `stream`, `temperature`, `max_tokens` / `max_completion_tokens`. Other fields are ignored.
- `POST /v1/messages`: Anthropic's Messages API: `system`, `messages` (`text`, `tool_use` and `tool_result` blocks), `tools` (`input_schema`), `stream` (named events), `temperature`, `max_tokens`. Other fields and blocks are ignored. Both APIs prompt the model the same way.

```sh
curl -s http://127.0.0.1:11435/v1/chat/completions \
  -d '{"messages":[{"role":"user","content":"Say hello in five words."}]}'
```

## How it works, and its limits

- **Tool calls are returned, not run.** FoundationModels runs tools in the same process, but a gateway wants the calls handed back. Each request tool becomes a FoundationModels `Tool` whose arguments schema is built at run time from the JSON schema (`DynamicGenerationSchema`: objects, strings, numbers, integers, booleans, arrays, enums, anyOf, required and optional properties). Its `call` records the arguments and throws, which stops generation; the answer then has `finish_reason: "tool_calls"`. The `@Generable` macros are not used: they need a compiler plugin that Command Line Tools lack. Only the first call the model makes is returned, and `$ref` in a schema falls back to a string.
- **Conversations are replayed in the prompt.** System messages become the session's instructions. Earlier turns, assistant tool calls and tool results are written into the prompt as a labelled transcript, because a session takes one prompt.
- **Streaming** sends text as the model writes it. When tools are in the request the answer is computed in full first and then sent as chunks, since a tool call can come at any point.
- **The context is small**: 4096 tokens for prompt and answer together on the machine this was written on (`check` reports it). When it is exceeded the reply is HTTP 400 with `{"error":{"type":"context_length_exceeded",...}}`. Guardrail refusals are 400 `content_filter`, an unavailable model is 503 `model_unavailable`.
- **`usage` is an estimate** (about four characters a token, marked `"estimated": true`), as the framework reports no counts to this program.
- Each request gets a fresh session; nothing is remembered between requests.
