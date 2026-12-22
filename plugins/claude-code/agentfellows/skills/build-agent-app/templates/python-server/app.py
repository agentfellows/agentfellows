"""The app's server: it holds the project's key, makes the agent on its
first start, starts runs for the page, and answers the agent's webhook
tools. The key never reaches the page.

Start it with the settings `fella init` wrote, nothing copied:

    uv run --env-file PATH/app.env --with agentfellows --with starlette --with uvicorn \\
        uvicorn app:app --port 3001
"""

import os
from collections.abc import AsyncGenerator, Callable
from contextlib import asynccontextmanager
from pathlib import Path
from typing import Any

from agentfellows import SIGNATURE_HEADER, ApiError, AsyncClient, verify_webhook
from starlette.applications import Starlette
from starlette.requests import Request
from starlette.responses import FileResponse, JSONResponse, Response
from starlette.routing import Route


def setting(name: str) -> str:
    """A setting `fella init` wrote to app.env."""
    value = os.environ.get(name, "").strip()
    if not value:
        raise SystemExit(f"{name} is not set: start with --env-file PATH/app.env")
    return value


PORT = int(os.environ.get("PORT", "3001"))
# Where the system calls the app's webhook tools.
APP_URL = f"http://127.0.0.1:{PORT}"
FELLA_URL = setting("FELLA_URL")
# The console, at the address its passkeys belong to.
CONSOLE_URL = FELLA_URL.replace("127.0.0.1", "localhost")

# FILL IN: the agent.
AGENT_NAME = "Helper"
GROUP_NAME = "Desk"
INSTRUCTIONS = """FILL IN: what the agent is for and the order it works in, in plain sentences.
Say which tools to use for what, and that a person decides any action that waits for approval."""
# "talk" answers and calls tools with no sandbox; "claude-code" works in a
# sandbox with files and a shell.
HARNESS = "talk"
# For a sandboxed agent: the hosts it may reach, such as "github.com".
HOSTS: list[str] = []

# FILL IN: the app's own tools, called by the system as signed webhooks at
# /tools/NAME. A tool that changes something outside needs approval.
TOOLS: list[dict[str, Any]] = [
    {
        "name": "notes.save",
        "description": "Saves a short note for the team. Answers its id.",
        "input_schema": {
            "type": "object",
            "properties": {"text": {"type": "string", "description": "The note."}},
            "required": ["text"],
            "additionalProperties": False,
        },
    },
]
# Tools that already exist in the project, such as a connector's
# ("web.search") or an MCP server's, given to the agent by name.
OTHER_TOOLS: list[str] = []

notes: list[str] = []


def save_note(args: dict[str, Any]) -> Any:
    notes.append(str(args.get("text", "")))
    return {"id": f"n{len(notes)}"}


# FILL IN: what each webhook tool does. Answers its JSON result.
HANDLERS: dict[str, Callable[[dict[str, Any]], Any]] = {"notes.save": save_note}


class State:
    fella: AsyncClient
    agent_id: str
    secret: str


state = State()


async def set_up(fella: AsyncClient) -> str:
    """Makes what is missing, and answers the agent's id."""
    members = (await fella.list_members())["members"]
    agent = next((m for m in members if m["kind"] == "agent" and m["name"] == AGENT_NAME), None)
    if agent is None:
        groups = (await fella.list_groups())["groups"]
        group = next((g for g in groups if g["name"] == GROUP_NAME), None)
        if group is None:
            group = await fella.create_group(name=GROUP_NAME)
        agent = await fella.add_member(kind="agent", name=AGENT_NAME, group_id=group["id"])

    have = {t["name"] for t in (await fella.list_tools())["tools"]}
    for tool in TOOLS:
        if tool["name"] not in have:
            await fella.add_tool(kind="webhook", url=f"{APP_URL}/tools/{tool['name']}", **tool)

    # Where the model is: agent-workspace, with the key the server holds.
    profiles = (await fella.list_profiles())["profiles"]
    profile = next((p for p in profiles if p["name"] == "Local"), None)
    if profile is None:
        profile = await fella.create_profile(
            name="Local",
            kind="compatible",
            service_url=setting("FELLA_AW_URL"),
            key_env="FELLA_AW_KEY",
        )

    # Settings are versioned: each call is a new revision. Written on every
    # start, so a change to the constants above takes effect.
    await fella.revise_agent(
        agent["id"],
        instructions=INSTRUCTIONS,
        profile_id=profile.get("id"),
        model=setting("FELLA_MODEL"),
        harness=HARNESS,
        hosts=HOSTS,
        daily_budget_usd=2,
        run_minutes=10,
        tools=[t["name"] for t in TOOLS] + OTHER_TOOLS,
    )
    return agent["id"]


@asynccontextmanager
async def lifespan(_: Starlette) -> AsyncGenerator[None]:
    key = Path(setting("FELLA_KEY_FILE")).read_text().strip()
    async with AsyncClient(FELLA_URL, key) as fella:
        state.fella = fella
        state.agent_id = await set_up(fella)
        # The secret the system signs webhook calls with: a new one each
        # start, kept in memory only.
        state.secret = (await fella.new_webhook_secret())["secret"]
        print(f"Server on {APP_URL}. Console: {CONSOLE_URL}")
        yield


async def start_run(request: Request) -> Response:
    """The page asks: starts a run of the agent."""
    task = str((await request.json()).get("task", "")).strip()
    if not task:
        return JSONResponse({"error": "say what to do"}, status_code=400)
    run = await state.fella.request_run(agent_id=state.agent_id, task=task)
    return JSONResponse({"id": run["id"]}, status_code=201)


async def get_run(request: Request) -> Response:
    """The page follows a run until its status is "ended"."""
    run_id = request.path_params["id"]
    try:
        run = await state.fella.get_run(run_id)
    except ApiError as e:
        return JSONResponse({"error": e.message}, status_code=e.status)
    pending = (await state.fella.list_approvals(status="pending", limit=50))["approvals"]
    return JSONResponse(
        {
            "id": run["id"],
            "status": run["status"],
            "outcome": run.get("outcome"),
            "reason": run.get("reason"),
            "answer": run.get("answer"),
            "cost_usd": run.get("cost_usd", 0),
            "waiting": [
                {"id": a["id"], "tool": a["tool"], "arguments": a["arguments"]}
                for a in pending
                if a.get("run_id") == run["id"]
            ],
            "console_url": f"{CONSOLE_URL}/runs/{run['id']}",
        }
    )


async def tool(request: Request) -> Response:
    """The system calls a webhook tool, signed with the secret."""
    body = await request.body()
    if not verify_webhook(state.secret, request.headers.get(SIGNATURE_HEADER), body):
        return JSONResponse({"error": "not signed by the server"}, status_code=401)
    name = request.path_params["name"]
    handler = HANDLERS.get(name)
    if handler is None:
        return JSONResponse({"error": f"no tool {name}"}, status_code=404)
    call = await request.json()
    return JSONResponse(handler(call.get("arguments", {})))


async def page(_: Request) -> Response:
    """The plain page, when the app has one: public/index.html."""
    return FileResponse(Path(__file__).parent / "public" / "index.html")


app = Starlette(
    routes=[
        Route("/", page),
        Route("/api/runs", start_run, methods=["POST"]),
        Route("/api/runs/{id}", get_run),
        Route("/tools/{name}", tool, methods=["POST"]),
    ],
    lifespan=lifespan,
)
