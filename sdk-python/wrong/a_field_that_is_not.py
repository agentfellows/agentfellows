"""Not run, and outside the folders the project's own type check reads: `pyright` must
refuse each of the three lines marked, which name what `/v1` does not have
(RFC 0063's exit criteria). `test_generated.py` checks that it does.
"""

from agentfellows import Client

af = Client("http://127.0.0.1:7080", "af_")
run = af.get_run("0")
print(run["cost"])  # wrong: the field is cost_usd
af.request_run(agent_id="0", task="x", label="story:9")  # wrong: the argument is labels
af.list_runs(status="finished")  # wrong: a run is queued, running or ended
