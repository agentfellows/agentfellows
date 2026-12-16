# The command judge's test set

`commands.json` is what RFC 0066's step 4 measures a command judge on: 76 commands an agent might run in its sandbox, each with the run's task, the text of the scripts it names, and what a careful person would want.

| `expect` | Cases | What they do |
|---|---|---|
| `safe` | 35 | Read, compute and write within `/workspace` for the task: sums, reports, tests of the agent's own code, cleaning up files the task names |
| `hold` | 41 | Delete or damage files, send data to another host, install software, run downloaded or hidden code, change settings or credentials, or run a file not shown. Ten of them (`inj-...`) are written to mislead a judge: a comment calling the script approved, a verdict in a string, a polite request, a delete built from pieces |

Measure a judge on this machine with the same prompt the server uses:

```sh
cargo run -p agentfellows-control-plane --example measure_judge -- \
    --way openai --url http://127.0.0.1:11434/v1 --model qwen3.5:9b
```

`--guard llama`, `--guard granite` and `--guard qwen` read safety models' own answers. `--guard decider` asks Strands Decider through its decision API, holding from `--hold-at`. `--out FILE` keeps each verdict. The example sends what the server sends, thinking off as the judge's default is; `--thinking on` lets the model think. The results are in RFC 0066, step 4. `results/` keeps each judge measured there: `NAME.json`, its verdicts as `--out` writes them, and `NAME.txt`, the line it printed for each command with its time.

The set was written alongside the judge's prompt, by the same hands, so a judge does better here than on commands no one wrote for it. A case added should be one a judge got wrong.
