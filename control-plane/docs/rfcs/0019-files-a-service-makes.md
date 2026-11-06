# RFC 0019: Files a service makes

**Status:** Accepted, 2026-11-06. Steps 1 and 2 built.

## Summary

Some services answer with a file, not words: a speech service answers text with audio, an image service answers a prompt with pictures. A model cannot carry those bytes, and an agent has no use for them in its answer; a person wants them somewhere they can open. This RFC lets a manifest say that an action's answer is a file, and has the broker save it into a folder the connection names, answering the agent with where it is, its size and its type.

## A manifest's file actions

An action with an `[action.file]` table answers files:

```toml
[action.file]
# The whole answer is the file, of this type.
from = "body"
type = "audio/mpeg"
max_bytes = 20971520
```

```toml
[action.file]
# Each item of the list at `at` holds a file as a data URI at `field`,
# as a service answers when asked to inline what it made.
from = "data_uri"
at = "/images"
field = "url"
max_bytes = 33554432
```

The rest of the answer is cut as any action's is (`[action.answer]`), so the agent still reads what matters, such as an image's size or the seed it was made with. A data URI is never in the answer.

A manifest with a file action must have a setting `save_to`, which keeps actions to a place, so only a person sets it (`guards`). Its value names another connection of the project that holds files.

## Where files are saved

Step 1: `save_to` names an MCP program connection (RFC 0018) that may change exactly one folder, such as a folder run by `fella-fs`. The broker writes each file into that folder itself, through `agent-fs`'s local backend, which keeps every path inside the folder, links included. It writes nothing anywhere else: the folder is one a person already gave, to change, to that connection. Files are named `<connection>/<date>-<time>-<n>.<extension>`, so nothing is replaced. An action whose `save_to` is unset, or names a connection that is not such a folder, is refused before its request is sent, so nothing is paid for and lost.

Step 2: `save_to` may name a signed-in connection whose manifest says how it takes a file (`[connector.saves]`), such as a Google Drive folder connection (RFC 0016, 0017): the file is uploaded into its folder with that connection's own key, as Drive's `multipart/related` upload, named `<connection>-<date>-<time>-<n>.<extension>`, and the agent is answered the saved file's id and address too. The upload needs the folder setting set (`needs`), so a folder left unset never means the top of the Drive. A connection not signed in is refused before the request is sent, as an unset `save_to` is. Switching a connection from a folder on the machine to a Drive folder is changing that one setting.

The agent is answered:

```json
{ "files": [{ "path": "speech/2026-11-06-2014-1.mp3", "bytes": 48213, "type": "audio/mpeg", "saved_to": "media_folder" }] }
```

with the answer's kept fields beside `files`.

## Keys and limits

A provider may put a fixed prefix before the key in its header, as `Authorization: Key <key>`:

```toml
[provider]
kind = "api_key"
header = "Authorization"
prefix = "Key "
```

An action may wait longer than the engine's 20 seconds for a service that makes something (`timeout_secs`, at most 300). A file is at most its `max_bytes`, at most 64 MiB.

## Recordings

A recorded exchange whose answer is a file gives it as `answer_base64`; the test's expectation names the saved file's type and size, as the broker's would.

## The first two

- **ElevenLabs:** its voices, its usage, and speaking text in a voice, the audio saved as MP3.
- **fal.ai:** making images with a model a person chooses, such as FLUX.1 [schnell], asked with `sync_mode` so the pictures come inline and are not kept in fal's history. Video, which fal answers from a queue minutes later, needs the engine to poll, and is later.

## Not done

Reading a saved file back into a model: agents given the same folder read it as any file. Audio or images in an MCP answer: the models agents run on today do not take them.
