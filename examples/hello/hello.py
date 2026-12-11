"""One agent answers one question:

    uv run --env-file PATH/app.env --with ../../sdk-python hello.py "What is a message queue?"

app.env is written by `fella init`. The agent is made the first time and
used again after that.
"""

import os
import sys
import time
from pathlib import Path

from agentfellows import ApiError, Client


def setting(name: str) -> str:
    """A setting `fella init` wrote to app.env."""
    value = os.environ.get(name)
    if not value:
        raise SystemExit(f"{name} is not set: run with --env-file PATH/app.env")
    return value


fella = Client(
    base_url=setting("FELLA_URL"),
    key=Path(setting("FELLA_KEY_FILE")).read_text().strip(),
)


def agent() -> str:
    """The agent's id, making the agent if the project does not have it."""
    members = fella.list_members()["members"]
    ada = next((m for m in members if m["kind"] == "agent" and m["name"] == "Ada"), None)
    if ada is None:
        groups = fella.list_groups()["groups"]
        group = groups[0] if groups else fella.create_group(name="Desk")
        ada = fella.add_member(kind="agent", name="Ada", group_id=group["id"])
    try:
        fella.get_agent(ada["id"])
        return ada["id"]
    except ApiError as error:
        # Not found: the member has no settings yet.
        if error.status != 404:
            raise

    # Where its model is: agent-workspace, with the key the server holds.
    profiles = fella.list_profiles()["profiles"]
    profile = next((p for p in profiles if p["name"] == "Local"), None)
    if profile is None:
        profile = fella.create_profile(
            name="Local",
            kind="compatible",
            service_url=setting("FELLA_AW_URL"),
            key_env="FELLA_AW_KEY",
        )
    fella.revise_agent(
        ada["id"],
        instructions="Answer the question in a few plain sentences.",
        profile_id=profile.get("id"),
        model=setting("FELLA_MODEL"),
        # It only talks, so it needs no sandbox.
        harness="talk",
        daily_budget_usd=1,
        tools=[],
    )
    return ada["id"]


task = sys.argv[1] if len(sys.argv) > 1 else "What is a message queue?"
run = fella.request_run(agent_id=agent(), task=task)
while run["status"] != "ended":
    time.sleep(0.5)
    run = fella.get_run(run["id"])
if run["outcome"] != "done":
    raise SystemExit(f"The run ended {run['outcome']}: {run['reason']}")
print(run["answer"] or "The model answered nothing. Ask again, or use another model.")
