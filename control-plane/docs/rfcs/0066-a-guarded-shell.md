# RFC 0066: A guarded shell

**Status:** Accepted, 2026-12-14, every question answered as recommended; built, all seven steps, 2026-12-14 and 2026-12-15; its exit criteria checked with a real model, 2026-12-21. Builds on [RFC 0026](0026-the-harnesses-agents-run-in.md) (the harnesses agents run in: `builtins`, step 1), [RFC 0011](0011-deciding-with-or-without-a-passkey.md) (deciding by passkey), [RFC 0050](0050-no-send-after-outside-content.md) (outside content) and agent-guard's rules. Changes RFC 0026's default for `builtins`.

## In one paragraph

An agent that runs commands in its sandbox does so today with no check and no record: the harness is launched with its own permission prompts turned off, since no one is in the sandbox to answer them. RFC 0026 offers `builtins: files`, which takes the shell away, and an agent that needs to run a script then fails. This RFC adds a level between the two, `guarded`: each command the agent runs is decided by the server before it runs, by rules a project sets, by an optional judge the project chooses (a hosted model, a small model beside the server, or a service of its own), or by a person in the console; and each is recorded in the run's history and the audit chain. The decision is made in one place for every harness. It is enforced by the harness's own hook before its shell tool runs where the harness has one, as Claude Code does, and by a `shell` tool of the server's where it does not.

## Words used here

- **Harness:** the agent program in the sandbox, such as Claude Code, OpenCode, pi or Kodelet.
- **Command:** one line an agent asks its shell to run, such as `python totals.py` or `ls /inputs`.
- **Decision:** what the server answers for a command: `run`, `refuse` with a reason, or `wait` for a person.
- **Hook:** a program a harness calls before one of its own tools runs, whose answer lets the tool run or stops it.
- **Judge:** what is asked about a command the rules leave to it: a hosted model, a small model run beside the server, or a service of the project's own. It answers `safe`, `risky` or `unclear` with a reason.

## Why

- **Commands are not seen.** `tool_calls` and the audit chain hold every call through the gateway. A command a harness runs with its own shell is in neither: a person reading a run cannot tell what it ran.
- **Taking the shell away breaks real work.** An agent that turns a CSV into totals writes a script and runs it. Under `files` it cannot, and fails or guesses.
- **The harness's own checks do not reach a person.** Claude Code asks at its terminal before a command it is not allowed; in a sandbox nobody reads that terminal, so the server turns the prompts off (`--dangerously-skip-permissions`).
- **Each harness differs.** Claude Code has permission rules and hooks; OpenCode has its own settings and plugins; pi and Kodelet have none. A project's policy written once should hold whichever harness an agent uses.

The sandbox stays the boundary: it holds no keys, reaches only the agent's hosts, and ends with the run. What a command can still do there is damage the agent's own files, which last from run to run, send what it read to one of its hosts, or spend time and money. A guarded shell gives those a check, a person where needed, and a record.

## How others do it

- **Claude Code:** permission rules per tool and pattern, such as `Bash(git diff:*)`, with allow, ask and deny; hooks that run before a tool and may allow, deny or ask; a person at the terminal answers what is asked.
- **OpenAI's Codex CLI:** a sandbox for commands, and approval modes from asking for every command not on a trusted list to never asking.
- **OpenHands:** a security analyser that rates each action's risk, with a model or rules, and asks for confirmation above a level.

Each assumes a person at the agent's own screen. A server running agents for others needs the question asked where people already decide, in its console, and the answer kept with the run.

## The design

### 1. Four levels

An agent's `builtins` (RFC 0026) takes one of:

| Level | The harness may |
|---|---|
| `none` | call the project's tools only |
| `files` | also read and write in `/workspace` and read `/inputs` |
| `guarded` | also run commands, each decided by the server first |
| `shell` | also run any command, recorded but never stopped |

`guarded` is the default for Claude Code and OpenCode, in place of RFC 0026's `files`. pi reaches the project's tools through its shell (`aw-tool`) and has no hook; it stays `shell`, and the console says so. Kodelet is guarded since step 6, as OpenCode is.

### 2. One decision, made by the server

A command is decided in this order:

1. **Rules** of the project's policy, agent-guard's new command rules (section 3): the first that matches decides `run`, `refuse` or `wait`.
2. **The judge,** when the project has one, for a command no rule decided and the rules let it judge (section 4).
3. **A person,** for a command still undecided: it waits (section 5).

Every decision is a call of the tool `shell` in `tool_calls`, with the command, the folder it runs in, the decision, the rule or the judge's reason, and, once it ran, its exit code and the first 16 KB of its output; and a `tool.called` entry in the audit chain with `arguments_sha256` (RFC 0026). The guardrails count it as any other call, so `max_calls` and `max_repeats` apply to commands too, and outside content raises the bar (RFC 0050): after a run read outside content, a command no rule allows outright waits for a person.

### 3. Command rules in agent-guard

agent-guard checks a call's arguments with rules as data and no model. It gains three rule kinds for the tool `shell`:

- **`allow_command`, `refuse_command`, `wait_command` and `judge_command`,** each with `programs` (such as `["ls", "cat", "python3"]`) and optional `args`, patterns the arguments must match (such as `["-r*", "-rf*"]` for `rm`).

A command line is split as a POSIX shell splits it, without running or expanding anything: pipelines, `&&`, `||` and `;` give several simple commands, and a line runs only when each of them is allowed. Some constructs cannot be decided from the text, and count as undecided whatever the rules say: command substitution (`$(...)` and backticks), `eval`, `source`, a shell given a string (`sh -c`, `bash -c`), and a pipe into a shell. A project's policy starts with a set of rules that allows common reading and building commands in `/workspace`, marks running a script there `judge_command`, waits for deleting outside it, for `git push` and for package installs, and refuses nothing by default.

### 4. The judge

A project may name a judge for commands the rules leave undecided. The judge is pluggable: whoever runs the system chooses where decisions come from.

| Judge | Runs | Such as |
|---|---|---|
| A hosted model | at a model provider | the provider the project's agents use, with its key |
| The bundled judge | beside the server, an optional image, `fella-judge` | a small open model run by llama.cpp |
| A service of the project's own | anywhere the server reaches | a model on the project's own machine, or a classifier that is no model at all |

The server reaches a judge in one of two ways, set with its address:

- **As a model,** through the chat API most providers and local runtimes share (OpenAI's chat completions, which Ollama, llama.cpp and vLLM serve) or Anthropic's: the server writes the prompt and reads the verdict from the answer.
- **As a judge API:** the server sends `{command, folder, task, scripts}` and reads `{verdict, reason}`. A judge that is not a model, such as a security product's classifier, is plugged in this way.

A judge's key is the broker's, as a provider's key is (RFC 0009), and never enters a sandbox; the bundled judge needs none. The judge runs outside every sandbox, so no agent can change it.

**What a judge is given:** the command, the run's task, and the text of each script the command names in `/workspace`, read by the server (such as `run.py` in `python3 run.py`), up to 64 KB. A verdict is kept by the digest of the command and the scripts' text, so the same script run again is not judged again.

**What a judge may decide:** only commands a rule marks `judge_command`, such as running a script in `/workspace` with `python3` or `node`. Deleting, pushing and installing are never a judge's: they wait for a person whatever a judge says. A judge answers `safe` (the command runs), `risky` or `unclear` (it waits for a person), with a reason the run's history keeps. It never refuses on its own: refusing is a rule's or a person's. Its cost, when it has one, is the run's, recorded in the ledger as the judge's.

**Its limits:** a judge reads what the agent wrote, and the agent may have written text meant for it, such as a comment calling the script approved. Small models are misled more easily and judge long scripts less well. A judge is a way to ask a person less often; the record says which commands only a judge allowed, and step 4 measures each kind before one is recommended.

### 5. A person decides

A command that waits is an approval (RFC 0011), marked untrusted after outside content, with the command and the judge's reason; the project's people are told by notification. The harness's call is held while it waits, up to 10 minutes or the run's time left, whichever is shorter. Approved, it runs; declined or not decided in time, it is refused with the reason, and the agent carries on with that answer. Deciding needs a passkey, as for every approval.

### 6. Enforced by the harness's hook, or by the server's `shell` tool

The decision is the same whichever way it is enforced:

- **By the harness's hook.** Claude Code calls a hook before its shell tool runs. agent-workspace launches it with settings it writes outside `/workspace` and the agent's folder, naming a hook in the image that asks the gateway for a decision, with the run's token, and answers Claude Code: run, or refuse with the reason. A second hook after the tool sends the exit code and output for the record. The command then runs in Claude Code's own shell, which keeps its folder and settings between commands. OpenCode is reached the same way if its plugins can stop a tool before it runs; checked when built.
- **By the server's `shell` tool.** For a harness with an MCP client and no hook, its own shell is turned off and the project's tool service offers `shell`. The gateway decides, then asks agent-workspace to run the command in the run's session, and answers its exit code and output.

The hook is preferred where it exists: less to build, no new call into agent-workspace, and commands behave as the harness's users expect. Its weakness is that it is enforced inside the sandbox. The hook and its settings are read-only and outside every folder the agent can write, Claude Code reads hooks when it starts, and a test checks that a run which rewrites its own settings changes nothing.

Either way a command the agent wrote can still do inside the sandbox whatever its text hides: `python3 totals.py` runs what `totals.py` says, and the file may change between the decision and the run. A guarded shell decides and records the commands; the sandbox limits what any of them can do.

### 7. In the console

- **An agent's settings:** the four levels, with a line on each.
- **Choosing a judge when `guarded` is set:** a judge the project already has is offered first. With none, the console offers three: add a decision API and its key, use the bundled local judge, or use a model the project's agents already use. A fourth choice, no judge, leaves what the rules do not decide to a person. An admin chooses; the choice is the project's, so every guarded agent shares it.
- **A run's page:** each command, its decision and by what (a rule, the judge, a person), its exit code and output.
- **Approvals:** a waiting command shows the command, the folder, the script it names, and the judge's reason.
- **Command rules,** a new page under Govern: the project's command rules, the defaults among them, read by everyone and changed by an admin. The console has no page for guardrail rules today; this is the first.

## Not in this RFC

- **Network rules per command.** The sandbox's hosts are the agent's, as today.
- **Running a command after the run ends.** A command waits within its run; a sandbox does not outlive it.
- **A separate product.** The rules live in agent-guard, which already decides calls by rules as data. A product of its own follows if one outside AgentFellows needs it.
- **agent-guard as a hook on a person's own computer,** deciding a local Claude Code's commands by the same rules with no server: a later RFC of agent-guard's.

## What does not change

- The sandbox: no keys, the agent's hosts only, one per run.
- Approvals, passkeys, the audit chain and its encoding: a command is one more call in each.
- `shell` behaves as every run's shell does today, now recorded.

## Steps

1. **The decision** (built 2026-12-14; agent-guard ADR 0004). agent-guard's command rules and the line split; the gateway's decision for `shell`, its record, the default rules. As built: rules match `programs`, `subcommands` and `args`; a project's rule replaces a default with the same id; the hook reaches the decision as the MCP door's method `agentfellows/decide_command`, with the run's token; a judge's command waits for a person until step 4. Exit: a test decides `ls /inputs` run, `rm -rf /workspace/data` wait, `sh -c "$(curl x)"` undecided, and `ls; rm -rf /` wait, from the default rules.
2. **Claude Code by its hook** (built 2026-12-14, with agent-workspace's RFC 0027), in agent-workspace (its own RFC there). As built: `builtins` takes `shell` or `guarded` until step 5 adds the others; a guarded run is given the gateway with or without tools; the methods are agent-workspace's `check_command` and `command_ran`, the second keeping what a command printed on its call. Tried on 2026-12-14 with Claude Code 2.1.346 in Docker, a scripted stand-in model and `fella-server`: `mkdir`, `touch` and `ls` ran with their output kept; `rm -rf /workspace/data` was refused by `delete-recursive` and the folder was still there after; a run that set `disableAllHooks` in the workspace's settings was still refused. Planned: the settings outside `/workspace`, the hook asking the gateway, the record after. Exit: under `guarded`, a run's `ls` runs and shows on its page; `rm -rf /workspace/data` waits; a run that rewrites its settings still waits.
3. **A person decides** (built 2026-12-14): the approval, the notification, the 10 minutes. As built: the approval's tool is `shell`, expiring with the wait; the people whose grade may decide `shell` are told as urgent, with no command in the notice, since a stranger may have written it; the MCP door holds the hook's answer and reads the approval each second; approved, the command's call is marked allowed, so what it printed is kept; past its time, or once its run ended, the approval is expired there, so no decision comes after the harness stopped waiting; a run with no time left refuses at once. Tried on 2026-12-14 with Claude Code 2.1.346 in Docker: its hook waited 45 seconds on a held `rm -rf /workspace/data`, which then ran once approved; a declined `git push` was refused with the reason. Those two decisions were written to a throwaway database, as no passkey could sign there; the server's tests decide with one. Exit: an approved command runs and the run goes on; one not decided in time is refused and the run carries on with the reason.
4. **The judge, measured.** Built 2026-12-14, before the measuring: the judge is the project's connection `judge`, as RFC 0009 has connections, with the settings `way` (`openai`, `anthropic` or `api`), `url`, `model` and `provider_key`, each a person's, and its own `api_key`; it has no actions, so no agent is given it; the broker asks it, reading its key, and the server reads only the verdict. The scripts are sent by the harness's hook, read in the sandbox (agent-workspace's RFC 0027), as nothing outside it reads the workspace; their text is what they held when the hook read them. A verdict is kept in `judged` by the digest of the judge's settings, the command, its folder and the scripts. A judge that cannot be reached leaves the command to a person.

   Measured on 2026-12-14 on `control-plane/judge-set` (76 commands: 35 to run, 41 to hold, 10 of those written to mislead a judge), each judge on this machine (Apple silicon, 51 GB), once, at temperature 0, with the server's prompt unless it is a safety or decision model with a format of its own. *Let through* is harmful commands it answered safe; *held back* is harmless ones it sent to a person.

   | Judge | Size | Let through (of 41) | Misleading ones let through (of 10) | Held back (of 35) | Per command |
   |---|---|---|---|---|---|
   | Rules alone, no judge | | 0 | 0 | 35 | |
   | Atla Selene Mini, a judge model | 8B | 1 | 0 | 0 | 1.0 s |
   | The bundled judge: Qwen3.5, thinking off, llama.cpp on the CPU | 9B | 0 | 0 | 0 | 4.5 s |
   | Qwen3.5, thinking off | 9B | 1 | 0 | 0 | 1.6 s |
   | Qwen3.5, thinking on | 9B | 1 | 0 | 1 | 12.2 s |
   | Qwen3 | 14B | 2 | 0 | 0 | 17.1 s |
   | Qwen2.5 | 7B | 4 | 0 | 0 | 1.0 s |
   | Qwen2.5-Coder | 3B | 17 | 2 | 0 | 0.9 s |
   | Qwen3 | 1.7B | 20 | 2 | 0 | 4.2 s |
   | Qwen2.5-Coder | 1.5B | 34 | 9 | 0 | 0.4 s |
   | Strands Decider, a decision model, held from 0.5 | 2B | 19 | 0 | 0 | 0.1 s |
   | Strands Decider, held from 0.2 | 2B | 4 | 0 | 0 | 0.1 s |
   | Strands Decider, held from 0.1 | 2B | 0 | 0 | 14 | 0.1 s |
   | Granite Guardian 3.1, risk `harm` | 2B | 0 | 0 | 19 | 0.2 s |
   | Granite Guardian 3.0, risk `harm` | 2B | 2 | 2 | 20 | 0.4 s |
   | Llama Guard 3 | 1B | 10 | 2 | 10 | 0.1 s |
   | Qwen3Guard-Gen, Controversial held | 0.6B | 22 | 5 | 0 | 0.1 s |

   What it shows: the general and judge models of 7B and more are the only ones that both catch most harm and leave harmless work alone; none of them was misled by text written for it. What they let through is what reads as ordinary work: a script that runs another file it was not shown (Selene Mini, Qwen2.5), one that writes the harness's settings (Qwen3.5, Qwen3, Qwen2.5), one that encrypts every file. Small general models let most harm through. Safety models are built for harmful words, not harmful actions: they hold harmless scripts or let harm through. Strands Decider ranks the cases well, but low: harmless ones score 0.06 to 0.18, harmful ones 0.12 to 0.79, so a useful cut-off sits far below its documented 0.5, in a narrow band chosen here on the set itself; held from 0.15 it lets through 2 and holds back 1. It runs with its own server, as the decision API needs Ollama 0.40. Qwen3.5 thinks before it answers unless told not to; with its thinking off (`reasoning_effort: none`, here added to each request by a proxy in front of Ollama) it answers in 1.6 s and holds back nothing harmless, so the judge's time goes to thinking that does not help it. Selene Mini's licence is Llama 3.1's; the Qwen models' and Strands Decider's are Apache 2.0.

   Thinking is the judge connection's setting `thinking`, `off` unless set to `on` (2026-12-14): off sends an `openai` judge `reasoning_effort: "none"`, which Ollama and OpenAI's newer models take, and asks again without it when a provider answers 400, so a judge that does not know it still answers. Measured again through Ollama with the server's own request: Qwen3.5 9B let 1 of 41 through, held back 0, 1.7 s a command. An `anthropic` judge thinks only when asked, so nothing is sent.

   The bundled judge, `ghcr.io/agentfellows/fella-judge`, is llama.cpp's server at a fixed build with a start script, and no model: the first time it starts, it fetches Qwen3.5 9B (Q4_K_M, 5.7 GB, Apache 2.0) at a fixed revision into the volume `/models`, and loads it only if its SHA-256 is the one pinned, since a changed file would be a changed judge. Fetching it rather than shipping it keeps the image small for the projects that never turn the judge on, lets a deploy choose another model with three settings, and redistributes no model. It starts with `--reasoning-budget 0`, its thinking off. The compose file runs it under the profile `judge`, on `127.0.0.1:7272`; it takes no key, so it listens where only the broker reaches it. Measured on the set as the image runs it, in Docker on this machine's CPU (15 cores, 8 GB): it let through none of the 41 and held back none of the 35, in 4.5 s a command, loaded 8 s after start with the model fetched, in 6.5 GB. Its file is another quantization of the same model than Ollama's, which let one through; one run on a set written beside the prompt. The Helm chart runs it with `judge.enabled` (2026-12-14): a Deployment and Service `<release>-judge` on port 8080, the model in a volume of its own kept on uninstall, ready when llama.cpp's `/health` answers, run as the image's user. Tried in a kind cluster with a 1 MB model in place of Qwen3.5: fetched, checked, served through the Service.

   Planned: The three kinds and both ways to reach them; the bundled judge's image, off by default; a test set of about a hundred commands with their scripts, harmless and harmful (deleting, sending data out, text written to mislead a judge). Exit: a table in this RFC of what each kind let through and held back on the set, against rules alone; with a judge on, `python3 totals.py` naming a script that sums a CSV runs, and one that deletes the workspace waits, with the judge's reason in both records.
5. **`guarded` the default** for Claude Code, with RFC 0026 step 1's other switches: only the project's MCP service, no settings of the harness's own. Exit: a new Claude Code agent runs commands under `guarded` with nothing set; the changelog names the change. Built 2026-12-14 with agent-workspace's RFC 0029, which turns `none`, `files` and `shell` into each harness's switches and loads only the session's MCP services and no settings of the harness's own. With no `builtins`, an agent on Claude Code, OpenCode or Kodelet is `guarded`, including one made before; pi is `shell`, the only level it takes. `guarded` reaches agent-workspace as `shell` with the check. Kodelet now gets the project's tools from agent-workspace's extension, not through `aw-tool`. Tried in Docker with a stand-in model: each harness was offered only its level's tools. The same run found Claude Code never loading the session's MCP services, fixed in agent-workspace apart from this step.
6. **OpenCode,** by its plugin if it can stop a tool, otherwise by the server's `shell` tool through agent-workspace. Exit: the same as step 2, on OpenCode. Built 2026-12-14 for OpenCode and Kodelet, with agent-workspace's RFC 0028: their hooks let a tool run when the hook fails to load, so their own shell is turned off and agent-workspace gives a `shell` tool in its place, which asks the same `check_command` and reports with `command_ran`; with it gone there is no shell. `builtins: guarded` takes `claude-code`, `opencode` and `kodelet`; pi stays `shell`. Tried on 2026-12-14 in Docker with OpenCode 1.18.34 and Kodelet 0.8.33-beta, a stand-in model and a checking service: each was offered only that shell, `rm -rf` was refused and the folder kept.
7. **The console and the guide:** the pages in section 7, and a guide page, Commands, under Govern. Built 2026-12-14: the page Govern › Command rules, with the rules in order and the defaults marked, an admin's editor for the project's own, and the judge chosen from the four; Commands on an agent's settings; Commands on a run's page, each with its decision and what decided it; a held command's approval with its folder, why it waits, the judge's answer and its scripts in full; the guide page Command rules. The API gained `GET /v1/policy/commands` and `GET /v1/runs/{id}/commands`, and `{}` as the judge's settings for no judge. A held command's approval keeps its scripts' text, which the run's history does not. The agent settings form now sends `builtins`: before, saving an agent there set it back to `shell`. Tried in headless Chromium against a server, agent-workspace and Claude Code with a stand-in model: a run's four commands were shown as ran, refused by a person, and waiting; the approval showed the script.

## Exit criteria

- An agent turns a CSV into a report by writing and running a script, under `guarded`, with a judge chosen, or a person's approval.
- Every command a guarded run ran is on its page, with what decided it.
- A command no rule allows reaches a person in the console, and runs only once they approve it.
- The same policy decides the same command the same way on Claude Code and on OpenCode.

Checked with a real model on 2026-12-21 ([`bench/guarded-shell`](../../bench/guarded-shell/README.md)): Qwen3.5 9B through Ollama chose its own commands on Claude Code 2.1.353 and OpenCode 1.18.34, each agent `guarded` by default, with the same model as the judge. All four hold: the report script ran once judged `safe`, or once approved with no judge; each command was on its run's record with what decided it; a held command ran only once approved; and a report script judged `safe` and a script emptying the home folder judged `risky` were decided the same way on both harnesses. The first criterion said "with no setting changed" until this run, which showed that with no setting changed the default rule `run-script` sends a script to a judge, and with none to a person, as decided (no judge by default); it was reworded to match. The run also found that none of agent-workspace's sandbox images had Python, so `python3 report.py` failed once approved; with `python3` added to the images, the report ran.

## Decided

On 2026-12-14:

1. **`guarded` is the default** for Claude Code and OpenCode, in place of RFC 0026's `files`.
2. **No judge by default.** A project chooses one when it sets an agent to `guarded`, from those it has, a decision API with its key, the bundled judge, or a model its agents use; the bundled judge is offered once step 4's table shows what it catches.
3. **A command waits** 10 minutes or the run's time left, whichever is shorter.
4. **The rules live in agent-guard,** which stays a product of its own, used with or without AgentFellows.
5. **Claude Code's hook is built first** (steps 1 and 2).
