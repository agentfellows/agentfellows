"""The webhook tools: signatures, a ticket read, a reply kept, a refund paid once."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest
from agentfellows import sign_webhook

from tools import Answer, Desk

SECRET = "whs_test"


@pytest.fixture
def desk(tmp_path: Path) -> Desk:
    return Desk(tmp_path / "work.json")


def call(desk: Desk, tool: str, arguments: dict[str, Any], **more: Any) -> Answer:
    """A call as fella-server posts it, signed with the secret."""
    body = json.dumps({"tool": tool, "arguments": arguments, "run_id": "r1", **more}).encode()
    return desk.handle(tool, SECRET, sign_webhook(SECRET, body), body)


def test_a_call_without_the_servers_signature_is_refused(desk: Desk) -> None:
    body = json.dumps({"tool": "tickets.read", "arguments": {"ticket_id": "4177"}}).encode()
    assert desk.handle("tickets.read", SECRET, None, body)[0] == 401
    assert desk.handle("tickets.read", SECRET, sign_webhook("whs_other", body), body)[0] == 401
    # Signed, but for another body.
    assert desk.handle("tickets.read", SECRET, sign_webhook(SECRET, b"{}"), body)[0] == 401


def test_a_ticket_is_read_with_its_order(desk: Desk) -> None:
    status, ticket = call(desk, "tickets.read", {"ticket_id": "4177"})
    assert status == 200
    assert ticket["order"]["charges_usd"] == [49, 49]
    assert ticket["refunded_usd"] == 0
    assert call(desk, "tickets.read", {"ticket_id": "1"})[0] == 404


def test_a_reply_is_kept(desk: Desk) -> None:
    assert call(desk, "replies.draft", {"ticket_id": "4180", "text": " On its way. "}) == (
        200,
        {"drafted": True, "ticket_id": "4180"},
    )
    assert desk.work["4180"].get("reply") == "On its way."
    assert call(desk, "replies.draft", {"ticket_id": "4180", "text": ""})[0] == 400
    # Kept in the file: another start of the app reads it.
    assert Desk(desk.file).work["4180"].get("reply") == "On its way."


def test_a_refund_is_paid_once_and_never_beyond_what_was_paid(desk: Desk) -> None:
    refund = {"ticket_id": "4177", "amount_usd": 49, "reason": "Charged twice"}
    approved = {"proposal_id": "p1", "approved_by": {"kind": "person", "id": "person-1"}}
    assert call(desk, "refunds.issue", {**refund, "amount_usd": 500}, **approved)[0] == 400
    assert call(desk, "refunds.issue", {**refund, "amount_usd": "49"}, **approved)[0] == 400

    status, done = call(desk, "refunds.issue", refund, **approved)
    assert (status, done["amount_usd"]) == (200, 49.0)
    work = desk.work["4177"]
    assert work.get("approved_by") == "person-1"
    first = work.get("refunded_at")

    # A delivery repeated after a crash refunds nothing twice.
    status, again = call(desk, "refunds.issue", {**refund, "amount_usd": 98}, **approved)
    assert (status, again["amount_usd"]) == (200, 49.0)
    assert desk.work["4177"].get("refunded_at") == first


def test_an_unknown_tool_is_not_found(desk: Desk) -> None:
    assert call(desk, "tickets.close", {"ticket_id": "4177"})[0] == 404
