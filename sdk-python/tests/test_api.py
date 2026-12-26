"""The clients against a running fella-server: one test for each kind of
call that step 1 of RFC 0063 covers.
"""

from __future__ import annotations

import asyncio
import uuid

import httpx
import pytest
from conftest import Server

from agentfellows import ApiError, AsyncClient, Client, idempotency_key


@pytest.fixture
def af(server: Server) -> Client:
    return Client(server.base_url, server.key)


def test_an_answer_is_read(af: Client) -> None:
    project = af.get_project()
    assert project["name"] == "Desk"


def test_a_body_and_a_query(af: Client) -> None:
    ada = af.add_member(kind="agent", name="Ada")
    assert (ada["kind"], ada["name"], ada["status"]) == ("agent", "Ada", "active")
    assert ada["id"] in [m["id"] for m in af.list_members()["members"]]
    # A path parameter and a query parameter.
    assert af.list_runs(agent_id=ada["id"], limit=5)["runs"] == []


def test_none_is_sent_as_null_and_what_is_left_out_is_not(af: Client) -> None:
    # `group_id: null` is a member in no group; a field the server does not
    # know would be refused, so OMIT never reaches it.
    ben = af.add_member(kind="agent", name="Ben", group_id=None)
    assert "group_id" in ben and ben.get("group_id") is None


def test_a_refusal_is_an_api_error(af: Client) -> None:
    with pytest.raises(ApiError) as refused:
        af.get_run(str(uuid.uuid4()))
    error = refused.value
    assert (error.status, error.code) == (404, "not_found")
    assert error.request_id and error.message
    assert str(error).startswith("404 not_found: ")


def test_the_same_idempotency_key_makes_one(af: Client) -> None:
    key = idempotency_key()
    first = af.add_member(kind="agent", name="Cleo", idempotency_key=key)
    again = af.add_member(kind="agent", name="Cleo", idempotency_key=key)
    assert first["id"] == again["id"]


def test_text_is_read_as_text(af: Client) -> None:
    assert "fella_requests_total" in af.metrics()


def test_no_key_is_enough_for_health_and_refused_elsewhere(server: Server) -> None:
    with Client(server.base_url) as nobody:
        assert nobody.health() == {"ok": True}
        with pytest.raises(ApiError) as refused:
            nobody.get_project()
        assert (refused.value.status, refused.value.code) == (401, "unauthenticated")


def test_an_http_client_of_the_applications_own_is_left_open(server: Server) -> None:
    with httpx.Client(timeout=5) as own:
        with Client(server.base_url, server.key, http_client=own) as af:
            assert af.get_project()["name"] == "Desk"
        assert not own.is_closed


def test_the_async_client(server: Server) -> None:
    async def calls() -> None:
        async with AsyncClient(server.base_url, server.key) as af:
            project, members = await asyncio.gather(af.get_project(), af.list_members())
            assert project["name"] == "Desk"
            assert isinstance(members["members"], list)
            with pytest.raises(ApiError) as refused:
                await af.get_run(str(uuid.uuid4()))
            assert refused.value.code == "not_found"

    asyncio.run(calls())


def test_a_reserved_word_and_a_null_body_reach_the_server(af: Client) -> None:
    # `from_` is sent as `from`.
    hours = af.set_wake_settings(from_="09:00", to="17:00", time_zone="Europe/London")
    assert (hours.get("from"), hours.get("to")) == ("09:00", "17:00")
    # A null clears them again.
    assert af.set_wake_settings(from_=None, to=None).get("from") is None
    # A body of `null` clears a tier, and one never set is no error.
    af.set_tier(5, body=None)
    assert all(t.get("tier") != 5 for t in af.list_tiers()["tiers"])


def test_canvas_is_saved_on_and_a_canvas_that_is_not_there_is_not_found(af: Client) -> None:
    ada = af.add_member(kind="agent", name="Planner")
    profile = af.create_profile(
        name="Local canvas",
        kind="compatible",
        service_url="http://127.0.0.1:7171",
        key_env="AW_LOCAL_KEY",
    )
    saved = af.revise_agent(
        ada["id"],
        instructions="Plan with the person.",
        profile_id=profile.get("id"),
        model="qwen2.5:7b",
        daily_budget_usd=1,
        canvas="on",
    )
    assert saved["settings"].get("canvas") == "results/v2"
    run = af.request_run(agent_id=ada["id"], task="Plan the move.")
    assert af.list_run_canvases(run["id"])["canvases"] == []
    with pytest.raises(ApiError) as missing:
        af.answer_run_canvas(run["id"], 1, "decision_1", choice="pg")
    assert (missing.value.status, missing.value.code) == (404, "not_found")
