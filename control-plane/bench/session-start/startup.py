# RFC 0026 step 5: times a session's start for each harness, N runs each,
# one at a time, from the run's events: until the sandbox is ready, the
# harness has started, the first model request leaves, and that request's
# answer. See README.md for the settings it reads.
#
#   startup.py OUT HARNESSES N   e.g. results/mine.json pi,opencode,goose 5
import json, os, sys, time, urllib.request
from datetime import datetime
U = os.environ.get("FELLA_URL", "http://127.0.0.1:7080"); A = os.environ["BENCH_AGENT"]
K = open(os.environ["FELLA_KEY_FILE"]).read().strip()
OUT = sys.argv[1]; harnesses = sys.argv[2].split(","); n = int(sys.argv[3])
def call(method, path, body=None):
    req = urllib.request.Request(U + path, method=method, data=json.dumps(body).encode() if body is not None else None,
        headers={"Authorization": "Bearer " + K, "Content-Type": "application/json"})
    return json.load(urllib.request.urlopen(req))
def ts(s): return datetime.fromisoformat(s.replace("Z", "+00:00")).timestamp()
out = {}
for h in harnesses:
    s = call("GET", "/v1/agents/" + A)["settings"]; s["harness"] = h
    call("PUT", "/v1/agents/%s/settings" % A, s)
    rows = []
    for i in range(n):
        r = call("POST", "/v1/runs", {"agent_id": A, "task": "Reply with the one word: ready."})
        while (run := call("GET", "/v1/runs/" + r["id"]))["status"] != "ended": time.sleep(1)
        ev = call("GET", "/v1/runs/%s/events" % r["id"])["events"]
        first = {}
        for e in ev:
            first.setdefault(e["type"], e)
        c = ts(run["created_at"])
        req = first.get("model.request"); done = next((e for e in ev if e["type"] == "budget.consumed"), None)
        row = {"outcome": run["outcome"],
               "sandbox": ts(first["sandbox.ready"]["time"]) - c if "sandbox.ready" in first else None,
               "harness": ts(first["harness.started"]["time"]) - c if "harness.started" in first else None,
               "request": ts(req["time"]) - c if req else None,
               "model": ts(done["time"]) - ts(req["time"]) if req and done else None,
               "bytes": req["data"].get("bytes") if req else None}
        rows.append(row); print(h, i, row, flush=True)
    out[h] = rows
json.dump(out, open(OUT, "w"), indent=1)
