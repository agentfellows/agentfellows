# Conformance cases

[`conformance.json`](conformance.json) is the contract for anyone who wants to implement agent-canvas's kit in another language. It holds the cases the JavaScript kit passes, each with an input and the exact result it must give. If your implementation gives the same results, it behaves as the kit does, and a person or a model will not be able to tell the two apart.

The first user is the AgentFellows server, which checks `show` calls in Rust. A port of a few small pieces is much safer when both sides run the same file.

## What is in the file

```json
{
  "conformance": 1,
  "catalogId": "https://agentfellows.dev/canvas/catalogs/results/v2/catalog.json",
  "constants": { "limits": {}, "noteMax": 1000, "messageLimit": 12, "emptyFallback": "...", "a2uiVersion": "v1.0", "defaultSurfaceId": "answer" },
  "errorCodes": { "too_many_options": "A Decision has more than 3 options." },
  "choiceErrorCodes": { "unknown_option": "..." },
  "check": [], "flatten": [], "text": [], "choice": [], "salvage": []
}
```

- `conformance` is the version of the file's own shape. `catalogId` is the catalog the cases belong to: a case file is for one catalog id, and a new catalog id (`v3`) gets a new file.
- Every case has a `name`, which is its identity, and a `why`, one line on what it shows.
- The catalog's own files sit beside it: [`show.json`](show.json) is the schema of the nested answer, [`results.json`](results.json) is the flat form, and [`instructions.md`](instructions.md) is what the agent reads.

### `check`

An answer in, and whether it is valid. A refused answer comes with every problem it has:

```json
{ "name": "decision_with_four_options", "input": { "blocks": [] }, "ok": false,
  "errors": [{ "path": "/blocks/0/options", "code": "too_many_options" }] }
```

- `path` is a [JSON Pointer](https://www.rfc-editor.org/rfc/rfc6901) into the input. For a missing property (`required`) or a property that is not allowed (`additional_property`) it points at that property. For a total over the whole answer (`too_many_blocks`, `too_many_points`) it is `/blocks`. For `duplicate_option_id` it is the options list.
- `code` is one of the names in `errorCodes`. Each rule has its own, and a limit is named for what it limits (`too_many_rows`), so it does not depend on the schema keyword behind it.
- Compare `errors` as a set: the order is not part of the contract, and a problem that is found twice at the same path with the same code counts once. A refused answer has every problem listed, uncapped. The kit tells a model at most 12 of them (`messageLimit`) and counts the rest; that cap and the wording of every message are yours to choose. The kit's own sentences are written for a model to repair from, and they may change at any time.
- The cases cover each rule the schema holds (types, required and unknown properties, values, lengths, the limits at and just over each) and each rule only code can hold: the totals over the whole answer (200 blocks counting those inside sections, 1,000 chart points over all series), a recommendation that names no option, option ids that repeat, a title that is only a way out, and one question to a canvas.
- **One question.** An answer holds at most one `Decision` or `Confirm`, anywhere in it. Every question after the first, in reading order (a block, then the blocks inside it, then the next), is a `second_question` at that block's path.
- **A stranger's words are text.** A title that holds a sentence from an outside page, or markup, is valid. Only a title that is entirely a way out is refused: lower-case it, turn everything that is not a letter, a digit or a space into a space, collapse spaces, and compare with the words `none`, `neither`, `nothing`, `other`, `others`, `something else`, `anything else`, `something different`, `another option`, `no option` and `no preference`; or see whether it starts with `none`, `neither`, `not any` or `not one`, then `of`, then `these`, `those`, `them`, `the above`, `the options`, `the choices`, `the other` or `my options`, and no letter or digit follows directly. The cases `decline_*` and `decline_words_inside_a_longer_title` pin it down.
- **JSON text is left out.** The kit's `answer` accepts a `blocks` list that arrives as text holding JSON, reads it, and notes that it did. That is a convenience for small models in one host, and it is not part of this contract. `check` refuses such an input (`blocks_sent_as_json_text`), and a host may read the text itself before it calls `check`, as the kit does. What is part of the contract is how `salvage` reads such text when an answer fails twice.

### `flatten`

A nested answer in, and the A2UI messages out, ids included. The ids are deterministic: one block is `root`, several go under a `Section` called `root` with an empty title, and every other block is its name in lower case, an underscore and a count of the blocks of that name so far, taken in reading order, depth first, with a parent numbered before its children. `options.surfaceId` is the surface to build, `answer` when it is absent. The order of keys inside an object does not matter. `flatten` is defined for answers that `check` accepts.

### `text`

What the renderer's text form writes for an answer: Markdown, exact down to the blank lines. A case has either `input` (a nested answer: flatten it, then write its text) or `messages` (A2UI messages as they arrive, for the cases about a missing root, an unknown block and more than one surface). The cases cover every block, the way a stranger's words are escaped, and how numbers are shown (English, grouped by thousands with a comma, at most two decimals, rounded half away from zero).

### `choice`

The agent's next message for a person's choice. A case has an `input` (the answer, flattened for `surfaceId`, `answer` by default), an `action` (what the canvas raised) and either the `message` to give or the `error` code to refuse with. The checks happen in this order, and the first to fail gives the code: the shape of the action and its context (`bad_action`), the block (`unknown_block`), the action's name (`unknown_action`), the kind of block (`wrong_block_kind`), a way out on a Confirm (`decline_not_offered`), the option (`unknown_option`). A note is trimmed, cut to 1,000 whole characters, trimmed again, and left out if nothing is left. It is quoted with JSON's rules for strings (`"` and `\` and control characters escaped, other characters as they are).

### `salvage`

An input that failed twice, and what the person is shown instead: `salvage` is the Markdown of the one `Text` block the kit makes from the agent's words, and `fallbackText` is that block's text form. The cases include broken JSON text, whose strings are read without its keys or braces. A number is written as JavaScript writes it, so the cases use only plain ones. The cut at 10,000 characters counts whole characters and keeps 9,999 of them and an ellipsis.

## Using it from another language

1. Vendor the catalog's files and `conformance.json` from a tagged release, with the tag and a checksum beside them, and never edit them.
2. Write a test that reads the file and runs every case, comparing exactly (a deep equality of JSON values, except for the `check` errors, which are compared as sets).
3. Keep the test in your suite, so a new vendoring that changes a result fails it.

Whitespace is where ports most often differ. JavaScript's `trim` removes the characters its specification calls white space and line terminators, which includes the byte order mark and leaves out U+0085; Rust's `trim` goes by Unicode's White_Space property. The cases keep to ordinary spaces, tabs and line breaks, and a host that cares about the rest should say which it follows.

## What is in scope

The rules that exist twice once the kit is ported: the checks, `flatten`, the text form, the choice message and the fall-back. The catalog's JSON Schema is the schema's own to define, and a JSON Schema 2020-12 implementation checks it. How blocks are drawn, the theme and the canvas window are not in scope, since they belong to a renderer.

## Keeping it stable

- **A case's name never changes meaning.** If a rule changes, its cases get a new name, and the old ones are removed in the catalog version that removes the rule.
- **New cases may be added** at any time. A port that passes the old file may fail the new one, and that is how a gap is found.
- **A change to an expected output is a change of catalog version,** unless it fixes a bug. A fix is allowed inside a version, and is listed under Changes below, so that a port knows to follow it.
- **The file is generated.** `catalog/conformance.mjs` writes it from the kit and the renderer's text form, so it can never disagree with them, and `npm run check` fails when it is out of date. For the `check` cases the problems are also written by hand in the script, and the script stops when the kit says something else.
- **The file's own shape** (`conformance`) changes only when a reader of the file would need to change.

## Changes

- **2026-12-26, first version (`v2`).** One question to a canvas (`second_question`) is a rule of `check`, and `v2` keeps its id since no host had used it. Two bugs were fixed with the file: a block that is not an object (a string, a number) is now refused with `type` where it passed the schema, and the fall-back's cut counts whole characters where it counted UTF-16 units. The code rules for repeated option ids and for a way out as a title now run even when `recommended` is missing or not text, so such an answer gets all of its problems in one round.
