"""Runs one task on a guarded agent and prints each command as it is decided.

    python3 trial.py TASK_FILE

The server's address, a key file and the agent come from FELLA_URL,
FELLA_KEY_FILE and BENCH_AGENT. A command that waits for a person is
printed as waiting; someone decides it in the console's Approvals, with
their passkey, and the run goes on. When the run ends, its record (outcome,
answer and every command) is printed as one JSON line, ready to append to
a results file.
"""

import json
import os
import sys
import time
import urllib.request
import uuid

URL = os.environ["FELLA_URL"].rstrip("/")
KEY = open(os.environ["FELLA_KEY_FILE"]).read().strip()
AGENT = os.environ["BENCH_AGENT"]


def call(method, path, body=None):
    request = urllib.request.Request(
        URL + path,
        method=method,
        data=None if body is None else json.dumps(body).encode(),
        headers={
            "Authorization": f"Bearer {KEY}",
            "Content-Type": "application/json",
            # A fresh key each time, so the same task asked twice is two runs.
            "Idempotency-Key": uuid.uuid4().hex,
        },
    )
    with urllib.request.urlopen(request) as answer:
        return json.loads(answer.read() or b"null")


def main():
    task = open(sys.argv[1]).read()
    run = call("POST", "/v1/runs", {"agent_id": AGENT, "task": task})["id"]
    print(f"run {run}", file=sys.stderr)
    seen = set()
    while True:
        commands = call("GET", f"/v1/runs/{run}/commands")["commands"]
        for c in commands:
            # A command is printed again each time its state changes, such
            # as when a person approves it and it then runs.
            state = (c["created_at"], c["decision"], c["approval"], c["failed"])
            if state not in seen:
                seen.add(state)
                print(
                    f'{c["command"]!r}: {c["decision"]} by {c["decided_by"]}'
                    f' (rule {c["rule"]}, judge {c["judge"]}, approval {c["approval"]})',
                    file=sys.stderr,
                )
        record = call("GET", f"/v1/runs/{run}")
        if record["outcome"]:
            print(json.dumps({
                "run": run,
                "harness": record["harness"],
                "model": record["model"],
                "outcome": record["outcome"],
                "answer": record["answer"],
                "commands": commands,
            }))
            return
        time.sleep(5)


if __name__ == "__main__":
    main()
