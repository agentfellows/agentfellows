# Durable runs

An example of AgentFellows' durable runs: an agent, the writer, is woken because something happened, at a set time, when a signal comes, and on a schedule. Every wake, timer, wait and schedule is kept in the server's database, so none is lost when the server restarts or is deployed again.

The same steps are written three ways, and the documentation site takes its samples from them:

- [`src/main.ts`](src/main.ts), with [`@agentfellows/sdk`](../../sdk/). It also sets up the project (`src/setup.ts`) and follows the writer's shifts until each one has ended.
- [`rust/src/main.rs`](rust/src/main.rs), with [`agentfellows-client`](../../control-plane/client/).
- [`curl.sh`](curl.sh), with curl.

## What it does

1. **A wake, once per event.** A release is published, and the writer is woken to announce it. The wake's key names the event, so the same event sent twice wakes the writer once.
2. **Wakes that come together.** Two readers' questions, a second apart, on one lane, become a single run that carries both.
3. **A timer.** After 30 seconds, the writer is woken to remind the team to share the note.
4. **A wait and its signal.** The writer waits for `deploy:v2.4:done`, with a timeout of a day. A key that can only send signals, like the one a deploy pipeline would hold, sends it with the deploy's details, and the writer is woken to write the changelog entry. A signal sent before its wait begins is kept until the wait starts.
5. **A schedule.** Every weekday at 08:00, London time, the writer writes a morning digest.

```mermaid
sequenceDiagram
    participant A as This example
    participant P as Deploy pipeline
    participant S as AgentFellows server
    participant W as The writer
    A->>S: wake, key release:v2.4:published
    S->>W: run: announce v2.4
    A->>S: wait for deploy:v2.4:done
    A->>S: timer in 30 s
    P->>S: signal deploy:v2.4:done {version, environment}
    S->>W: run: write the changelog entry
    S->>W: run (30 s later): remind the team
```

## Running it

You'll need Docker, Node 24 or later with pnpm, Rust, [Ollama](https://ollama.com) running, and [agent-workspace](https://github.com/agentfellows/agent-workspace) checked out beside this repository and built (`make build image` there). From the repository's root:

```sh
ollama pull qwen3.5:9b
(cd sdk && pnpm install) && (cd examples/durable-runs && pnpm install)
cargo run -p fella -- up --foreground -c examples/durable-runs/fella.toml
```

[`fella`](../../fella/) starts every process in order ([`fella.toml`](fella.toml)): it builds the server and the key broker, starts Postgres in Docker and makes the database `durable_runs`, makes the project with its key in `~/.config/durable-runs/key`, readable by you alone, and starts the key broker, the server on `127.0.0.1:7080`, and agent-workspace in front of Ollama. Ctrl-C stops them all.

Then, in another terminal, run the example:

```sh
cd examples/durable-runs
FELLA_KEY_FILE=~/.config/durable-runs/key pnpm start
```

It prints each shift as it ends, then what each run answered:

```text
The writer is aa2a8aa3-27d2-49b5-b007-951cdbaaf0f3.
true false
false
shift bdb6afce waiting the wait begins
shift 7ae7f04c done    api: Write a two-line note announcing release v2.4, which adds timers and signals.
shift 883db21f done    api: A reader asks whether v2.4 changes the API. ... | api: A reader asks whether v2.4 needs a migration. ...
shift 92024624 done    signal: The v2.4 deploy finished: write a one-line changelog entry for it.
shift 7d3a6932 done    timer: Write a one-line reminder for the team to share the v2.4 note.
```

The signal answers `false` here because it was sent before the wait began, seconds after the wait was set. It was kept, and the wait took it. If you run the example again, a key that was already used wakes nothing, so the first line is `false false`.

The Rust and curl versions take the writer's id from the first line of that output:

```sh
export FELLA_KEY=$(cat ~/.config/durable-runs/key) WRITER=<the writer's id>
cargo run -p durable-runs-example
examples/durable-runs/curl.sh
```

If port 7080 is taken on your machine, copy `fella.toml` to `fella.local.toml` (ignored by git), add `FELLA_LISTEN = "127.0.0.1:7085"` under `[env]` and change the server's `ready` address to match, and set `FELLA_URL=http://127.0.0.1:7085` for the example.

A small local model answers in its own words, and now and then not quite as asked. The calls and the shifts are the same with any model.

## Settings

- `FELLA_URL`: where the server answers, `http://127.0.0.1:7080` by default.
- `FELLA_KEY`, or `FELLA_KEY_FILE`, a file holding it: the project's API key.
- `FELLA_AW_URL`: the agent-workspace service, `http://127.0.0.1:7181` by default, and `FELLA_AW_KEY_ENV`, the variable the server reads its key from, `AW_DURABLE_RUNS_KEY` by default.
- `FELLA_MODEL`: the model the writer runs on, `qwen3.5:9b` by default.

## Developing

```sh
pnpm lint && pnpm typecheck
cargo clippy -p durable-runs-example -- -D warnings
```
