"""The desk's own tools, which fella-server calls as webhooks: `tickets.read`
answers a ticket with its order, `replies.draft` keeps a reply for a person
to send, and `refunds.issue` refunds an order. Each call is checked for the
server's signature before anything is done; `refunds.issue` is called only
once a person has approved it.

Tickets come from `tickets.json`. What the agent adds, replies and refunds,
is kept in one JSON file, so a refund waiting for a person's approval is
still there after the app restarts.
"""

from __future__ import annotations

import json
import os
from datetime import UTC, datetime
from pathlib import Path
from typing import Any, NotRequired, TypedDict

from agentfellows import verify_webhook

HERE = Path(__file__).parent


class Order(TypedDict):
    id: str
    item: str
    charges_usd: list[float]
    delivered: bool


class Ticket(TypedDict):
    id: str
    customer: str
    subject: str
    message: str
    order: Order


class Work(TypedDict):
    """What the agent added to one ticket."""

    reply: NotRequired[str]
    refunded_usd: NotRequired[float]
    refund_reason: NotRequired[str]
    refunded_at: NotRequired[str]
    # The person who approved the refund.
    approved_by: NotRequired[str]


class Call(TypedDict):
    """A webhook call, as fella-server posts it."""

    tool: str
    arguments: dict[str, Any]
    run_id: str
    # Set when the call is an approved proposal's.
    proposal_id: NotRequired[str]
    approved_by: NotRequired[dict[str, str]]


# What a tool answers: a status and a JSON body.
Answer = tuple[int, dict[str, Any]]


class Desk:
    """The tickets, and the work kept beside them."""

    def __init__(self, file: Path | None = None) -> None:
        tickets: list[Ticket] = json.loads((HERE / "tickets.json").read_text())
        self.tickets = {t["id"]: t for t in tickets}
        # `SUPPORT_DESK_DATA`, or `.data/work.json` beside the app.
        self.file = file or Path(
            os.environ.get("SUPPORT_DESK_DATA") or HERE / ".data" / "work.json"
        )
        self.work: dict[str, Work] = {}
        if self.file.exists():
            self.work = json.loads(self.file.read_text())

    def save(self) -> None:
        self.file.parent.mkdir(parents=True, exist_ok=True)
        self.file.write_text(json.dumps(self.work, indent=2))

    def handle(self, tool: str, secret: str, signature: str | None, body: bytes) -> Answer:
        """Handles a webhook call to `tool`, after checking its signature against `secret`."""
        if not verify_webhook(secret, signature, body):
            return 401, {"error": "the signature is not the server's"}
        call: Call = json.loads(body)
        arguments = call["arguments"]
        ticket = self.tickets.get(str(arguments.get("ticket_id", "")))
        if ticket is None:
            return 404, {"error": f"there is no ticket {arguments.get('ticket_id')}"}
        work = self.work.setdefault(ticket["id"], {})
        if tool == "tickets.read":
            return 200, {**ticket, "refunded_usd": work.get("refunded_usd", 0)}
        if tool == "replies.draft":
            text = str(arguments.get("text", "")).strip()
            if not 1 <= len(text) <= 1200:
                return 400, {"error": "a reply is 1 to 1200 characters"}
            work["reply"] = text
            self.save()
            return 200, {"drafted": True, "ticket_id": ticket["id"]}
        if tool == "refunds.issue":
            amount = arguments.get("amount_usd")
            paid = sum(ticket["order"]["charges_usd"])
            if not isinstance(amount, int | float) or not 0 < amount <= paid:
                return 400, {"error": f"a refund is more than 0 and at most the ${paid:g} paid"}
            # A delivery repeated after a crash refunds nothing twice.
            if "refunded_at" not in work:
                work["refunded_usd"] = float(amount)
                work["refund_reason"] = str(arguments.get("reason", ""))
                work["refunded_at"] = datetime.now(UTC).isoformat()
                work["approved_by"] = call.get("approved_by", {}).get("id", "")
                self.save()
            return 200, {
                "refunded": True,
                "ticket_id": ticket["id"],
                "amount_usd": work.get("refunded_usd"),
            }
        return 404, {"error": f"no tool {tool}"}
