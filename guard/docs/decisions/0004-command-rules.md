# ADR 0004: Command rules

- **Status:** Accepted
- **Date:** 2026-12-14

## Context

An agent with a shell runs command lines, such as `python3 totals.py` or `rm -rf build`. An application wants to let common work run, have risky commands wait for a person, and refuse some outright, with rules it can store and show as it does for tool calls. A command line is one argument holding a small program: several commands joined by `;`, `&&` or `|`, quoting, and constructs whose effect the text alone does not show, such as `$(...)` or `sh -c`. A verdict of allow or deny, as `check` answers, cannot say "a person decides" or "a judge decides".

## Decision

We will add four rule kinds, `allow_command`, `refuse_command`, `wait_command` and `judge_command`, each matching commands by `programs`, and optionally `subcommands` and `args`, given to one shell tool.

- **`Policy::decide_command(tool, line)`** splits the line as a POSIX shell does, without running or expanding anything, into simple commands. Each is decided by the first command rule that matches it, in the policy's order. The line takes the strictest decision of its commands: run, judge, undecided, wait, refuse.
- **What the text does not show is undecided:** expanding a value (`$`), running a command inside a word (`` ` ``, `$(...)`), a subshell or group, process substitution, text written into the line (`<<`), a shell given a string or its input, and programs that run another command (`eval`, `sudo`, `xargs`, `env` and others). A command no rule matches is undecided too. An undecided line is the application's to put to a person.
- **`check` leaves command rules out,** and still applies call rules, such as `max_calls`, to the shell tool.
- **Default rules** ship as data, `Policy::default_command_rules()`, for a tool named `shell`. An application lists its own rules first.

The decision stays deterministic (ADR 0002). Judging a script, by a model or otherwise, is the application's: `judge_command` only says which commands it may judge.

## Consequences

- An application decides commands with rules as data, and knows why a line was not decided.
- Rules read a command's text, never what a script it runs does. `python3 totals.py` runs what `totals.py` says; the sandbox the command runs in is what limits it.
- Splitting refuses less common shell syntax as undecided rather than guessing, so some harmless lines reach a person. Rules and the splitter grow as real lines show the need.
- `Rule` gains four variants; code matching on `Rule` exhaustively adds them. The API may change before v0.1.0.
