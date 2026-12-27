#!/bin/sh
# The backend trials, in the order they were run: each scenario a few times
# on one planner app. Usage: run-all.sh APP "HARNESS/MODEL" "scenario:times ..."
app=$1; label=$2; plan=$3
for item in $plan; do
  scenario=${item%%:*}; n=${item##*:}
  i=0
  while [ "$i" -lt "$n" ]; do
    node trial.mjs "$scenario" "$app" "$label" trials.jsonl
    i=$((i + 1))
  done
done
