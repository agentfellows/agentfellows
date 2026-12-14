"""The support desk: one Starlette process. It sets up its project through
fella-server's API on start, answers its own webhook tools, serves the page,
and relays what the page asks for. The app's API key never reaches the
browser: the page sends only a person's own session, for what only a person
may do, which here is deciding a refund.

    uv run python app.py
"""

from __future__ import annotations

import os
from collections.abc import AsyncGenerator
from contextlib import asynccontextmanager
from pathlib import Path
from typing import Any

import uvicorn
from agentfellows import SIGNATURE_HEADER, ApiError, AsyncClient
from starlette.applications import Starlette
from starlette.requests import Request
from starlette.responses import FileResponse, JSONResponse, Response
from starlette.routing import Route

from project import Settings, set_up
from tools import Desk

HERE = Path(__file__).parent


def env(name: str, fallback: str | None = None) -> str:
    value = os.environ.get(name, "").strip() or fallback
    if value is None:
        raise SystemExit(f"support-desk: set {name}")
    return value


PORT = int(env("SUPPORT_DESK_PORT", "7091"))
# localhost and not 127.0.0.1: browsers refuse passkeys on an IP address.
APP_URL = f"http://localhost:{PORT}"
FELLA_URL = env("FELLA_URL", "http://127.0.0.1:7080")


def api_key() -> str:
    """The app's API key: `FELLA_KEY`, or the file `FELLA_KEY_FILE` names,
    as `fella-server init --key-file` writes it."""
    file = os.environ.get("FELLA_KEY_FILE", "").strip()
    if not os.environ.get("FELLA_KEY", "").strip() and file:
        return Path(file).expanduser().read_text().strip()
    return env("FELLA_KEY")


class State:
    """What the app holds while it runs."""

    fella: AsyncClient
    desk: Desk
    agent_id: str
    # The webhook secret: made at each start and kept only in memory.
    secret: str


state = State()


@asynccontextmanager
async def lifespan(_: Starlette) -> AsyncGenerator[None]:
    async with AsyncClient(FELLA_URL, api_key()) as fella:
        state.fella = fella
        state.desk = Desk()
        state.agent_id = await set_up(
            fella,
            Settings(
                app_url=APP_URL,
                aw_url=env("SUPPORT_DESK_AW_URL", "http://127.0.0.1:7181"),
                aw_key_env=env("SUPPORT_DESK_AW_KEY_ENV", "AW_SUPPORT_DESK_KEY"),
                model=env("SUPPORT_DESK_MODEL", "qwen3.5:9b"),
            ),
        )
        # A new secret replaces the one before: it is shown only once.
        state.secret = (await fella.new_webhook_secret())["secret"]
        print(f"support-desk: {APP_URL} (fella-server at {FELLA_URL})")
        yield


def as_person(request: Request) -> AsyncClient | None:
    """A client acting as the person whose session the page sent."""
    session = request.headers.get("authorization", "").removeprefix("Bearer ")
    return AsyncClient(FELLA_URL, session) if session.startswith("fs_") else None


async def tool(request: Request) -> Response:
    """A webhook call from fella-server to one of the desk's tools."""
    status, answer = state.desk.handle(
        request.path_params["name"],
        state.secret,
        request.headers.get(SIGNATURE_HEADER),
        await request.body(),
    )
    return JSONResponse(answer, status_code=status)


async def desk_state(_: Request) -> Response:
    """What the page shows, read every second."""
    fella = state.fella
    runs = await fella.list_runs(agent_id=state.agent_id, limit=8)
    approvals = await fella.list_approvals(limit=10)
    audit = await fella.list_audit(limit=30)
    people = await fella.list_people()
    tickets = [{**t, "work": state.desk.work.get(t["id"], {})} for t in state.desk.tickets.values()]
    return JSONResponse(
        {
            "tickets": tickets,
            "runs": runs["runs"],
            "approvals": approvals["approvals"],
            "audit": audit["events"],
            "people": [{"id": p["id"], "name": p["name"]} for p in people["people"]],
        }
    )


async def ask(request: Request) -> Response:
    """Gives the agent a ticket: a run labelled with it."""
    ticket = request.path_params["id"]
    if ticket not in state.desk.tickets:
        return JSONResponse({"error": f"there is no ticket {ticket}"}, status_code=404)
    run = await state.fella.request_run(
        agent_id=state.agent_id,
        task=f"Triage ticket {ticket}.",
        labels=[f"ticket:{ticket}"],
    )
    return JSONResponse(run, status_code=201)


async def join(request: Request) -> Response:
    """A person joins: invited with the app's key, then registers a passkey."""
    name = str((await request.json()).get("name", "")).strip()
    invited = await state.fella.invite_person(name=name)
    return JSONResponse(await state.fella.start_registration(invite=invited["invite"]))


async def join_finish(request: Request) -> Response:
    sent: dict[str, Any] = await request.json()
    done = await state.fella.finish_registration(
        ceremony=sent["ceremony"], credential=sent["credential"]
    )
    return JSONResponse(done)


async def sign_in(request: Request) -> Response:
    sent: dict[str, Any] = await request.json()
    return JSONResponse(await state.fella.start_sign_in(person_id=sent["person_id"]))


async def sign_in_finish(request: Request) -> Response:
    sent: dict[str, Any] = await request.json()
    done = await state.fella.finish_sign_in(
        ceremony=sent["ceremony"], credential=sent["credential"]
    )
    return JSONResponse(done)


async def decide(request: Request) -> Response:
    """Deciding a refund: the person's session starts it, their passkey signs it."""
    person = as_person(request)
    if person is None:
        return JSONResponse({"error": "sign in first"}, status_code=401)
    sent: dict[str, Any] = await request.json()
    decision = "approve" if sent.get("decision") == "approve" else "decline"
    async with person:
        return JSONResponse(await person.start_decision(sent["approval_id"], decision=decision))


async def decide_finish(request: Request) -> Response:
    person = as_person(request)
    if person is None:
        return JSONResponse({"error": "sign in first"}, status_code=401)
    sent: dict[str, Any] = await request.json()
    decision = "approve" if sent.get("decision") == "approve" else "decline"
    async with person:
        done = await person.finish_decision(
            sent["approval_id"],
            ceremony=sent["ceremony"],
            credential=sent["credential"],
            decision=decision,
        )
    return JSONResponse(done)


def page(name: str, kind: str) -> Route:
    """One of the page's files, never kept by the browser."""

    async def serve(_: Request) -> Response:
        return FileResponse(
            HERE / "public" / name, media_type=kind, headers={"cache-control": "no-store"}
        )

    return Route("/" if name == "index.html" else f"/{name}", serve)


async def refused(_: Request, error: Exception) -> Response:
    """The server's refusal, with its sentence, for the page to show."""
    assert isinstance(error, ApiError)
    return JSONResponse({"error": error.message}, status_code=error.status)


app = Starlette(
    lifespan=lifespan,
    exception_handlers={ApiError: refused},
    routes=[
        page("index.html", "text/html"),
        page("app.js", "text/javascript"),
        page("passkeys.js", "text/javascript"),
        Route("/tools/{name}", tool, methods=["POST"]),
        Route("/api/state", desk_state),
        Route("/api/tickets/{id}/ask", ask, methods=["POST"]),
        Route("/api/join", join, methods=["POST"]),
        Route("/api/join/finish", join_finish, methods=["POST"]),
        Route("/api/sign-in", sign_in, methods=["POST"]),
        Route("/api/sign-in/finish", sign_in_finish, methods=["POST"]),
        Route("/api/decide", decide, methods=["POST"]),
        Route("/api/decide/finish", decide_finish, methods=["POST"]),
    ],
)

if __name__ == "__main__":
    # On this machine only; localhost, so the browser and fella-server
    # reach it by the name passkeys need.
    uvicorn.run(app, host="localhost", port=PORT, log_level="warning")
