# Each trial's subagent tool calls, read from its runs' harness logs:
# subagent_run (the server's), goose's summon and OpenCode's task.
import json, os, re, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import split
# agent-workspace's sessions folder, where each session keeps harness.out;
# unset, the harness's own subagent calls are not counted.
SESS = os.environ.get("AW_SESSIONS", "")
PAT = re.compile(r'"(?:name|tool)"\s*:\s*"([A-Za-z0-9_.]*(?:subagent|summon|delegate|task)[A-Za-z0-9_.]*)"')


def subagent_calls(run_id):
    r = split.api("GET", "/v1/runs/" + run_id)
    sid = r.get("session_id")
    path = os.path.join(SESS, sid or "-", "harness.out")
    if not SESS or not sid or not os.path.exists(path):
        return None
    names = PAT.findall(open(path, errors="replace").read())
    return {n: names.count(n) for n in set(names)}


if __name__ == "__main__":
    for l in open(sys.argv[1]):
        row = json.loads(l)
        if row["outcome"] == "blocked":
            continue
        print(row["label"].split("/", 1)[1], subagent_calls(row["run"]))
