# RFC 0068 step 3: the lead on Claude Opus 5.5 with one helper, Reader, on
# Claude Sonnet 5.5, on the same harness and tools. Told to hand each piece
# to Reader (DIRECTED=1), or left to choose with Reader available. The
# comparison, the lead handing pieces to copies of itself, is RFC 0067's
# Claude run (results/opus-directed.jsonl, `server`).
#
# The helper reaches its model through $BENCH_HELPER_PROFILE, or the lead's
# profile.
#
#   helpers.py run CELLS REPEATS   CELLS like goose,opencode
import json, os, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import split  # noqa: E402
from desk_tools import TOOLS  # noqa: E402
from tasks import TASKS  # noqa: E402

LEAD = "claude-opus-5-5"
HELPER_MODEL = "claude-sonnet-5-5"
ABOUT = ("Looks up tickets, orders, deliveries, help articles and hours with the desk's tools, "
         "and answers with the facts it found.")
HAND = " Hand each of the three pieces to Reader, one subagent each, then combine their answers."
split.SPLIT = HAND
RESULTS = os.path.join(HERE, "results", os.environ.get("RESULTS", "helpers.jsonl"))
HELPER_PROFILE = os.environ.get("BENCH_HELPER_PROFILE", split.PROFILE)


def reader():
    """The helper's id, made once."""
    for m in split.api("GET", "/v1/members")["members"]:
        if m["kind"] == "agent" and m["name"] == "Reader":
            return m["id"]
    group = split.api("GET", "/v1/agents/" + split.A)["member"].get("group_id")
    made = split.api("POST", "/v1/members", {"kind": "agent", "name": "Reader", "group_id": group})
    if "id" not in made:
        raise SystemExit("Reader: %s" % made)
    return made["id"]


def setup(harness, helper):
    r = split.api("PUT", "/v1/agents/%s/settings" % helper, {
        "instructions": "You are a support desk researcher. Use the tools to answer the piece you are given; "
                        "do not invent data. Answer with the facts you found.",
        "profile_id": HELPER_PROFILE, "model": HELPER_MODEL, "harness": harness, "builtins": "none",
        "tools": [t[0] for t in TOOLS], "subagents": "off", "about": ABOUT,
        "run_minutes": 15, "runs_per_day": 500, "daily_budget_usd": 10000})
    if "error" in r:
        raise SystemExit("Reader settings: %s" % r)
    split.settings(LEAD, harness, "server")
    s = split.api("GET", "/v1/agents/" + split.A)["settings"]
    s["helpers"] = [helper]
    r = split.api("PUT", "/v1/agents/%s/settings" % split.A, s)
    if "error" in r:
        raise SystemExit("lead settings: %s" % r)


def main(cells, repeats):
    helper = reader()
    # A trial's runs: the lead's and its helper's since it began.
    def agent_runs(since):
        runs = []
        for a in (split.A, helper):
            runs += split.api("GET", "/v1/runs?agent_id=%s&limit=100" % a)["runs"]
        return [r for r in runs if split.seconds(r["created_at"]) >= since - 1]
    split.agent_runs = agent_runs
    done = {json.loads(l)["label"] for l in open(RESULTS)} if os.path.exists(RESULTS) else set()
    for rep in range(repeats):
        for harness in cells:
            setup(harness, helper)
            for name, task, check in TASKS:
                label = "%s/%s:helper/%s/%d" % (LEAD, harness, name, rep)
                if label in done:
                    continue
                row = split.trial(LEAD, harness, "helper", name, task, check, rep)
                if "error" in row:
                    print("could not start", label, row, flush=True)
                    continue
                # Which agent each subagent was.
                subs = [r for r in agent_runs(split.seconds(split.api("GET", "/v1/runs/" + row["run"])["created_at"]))
                        if r.get("subagent") and r.get("parent_run_id") == row["run"]]
                row["by_helper"] = sum(1 for r in subs if r["agent_id"] == helper)
                row["by_self"] = sum(1 for r in subs if r["agent_id"] == split.A)
                with open(RESULTS, "a") as f:
                    f.write(json.dumps(row) + "\n")
                print(json.dumps({k: row[k] for k in ("label", "outcome", "passed", "subagents", "by_helper",
                                                      "by_self", "seconds", "cost_usd")}), flush=True)


if __name__ == "__main__":
    main(sys.argv[2].split(","), int(sys.argv[3]))
