# The ten tasks of RFC 0026 step 6's comparison, each with the check that
# says it was done, from the run's calls (as calls.jsonl has them) and its
# answer.

TOOLS = [
    ("desk.hours", "The support desk's opening hours on one day of the week.",
     {"type": "object", "properties": {"day": {"type": "string", "description": "A day of the week, such as monday."}}, "required": ["day"]}),
    ("tickets.list", "Support tickets, newest first, each with its id, customer, subject, topic, status and the day it was opened.",
     {"type": "object", "properties": {"status": {"type": "string", "enum": ["open", "closed", "any"]}, "topic": {"type": "string"}}}),
    ("tickets.get", "One support ticket by its id, such as T-101.",
     {"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"]}),
    ("tickets.reply", "Send a reply to the customer of a ticket.",
     {"type": "object", "properties": {"id": {"type": "string"}, "text": {"type": "string"}}, "required": ["id", "text"]}),
    ("kb.search", "Search the help articles; answers the matching articles' text.",
     {"type": "object", "properties": {"query": {"type": "string"}}, "required": ["query"]}),
    ("orders.get", "One order by its id, such as O-5531: its status and delivery.",
     {"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"]}),
    ("web.fetch", "The text of a web page.",
     {"type": "object", "properties": {"url": {"type": "string"}}, "required": ["url"]}),
    ("notes.save", "Save a note for the team, with a title and a text.",
     {"type": "object", "properties": {"title": {"type": "string"}, "text": {"type": "string"}}, "required": ["title", "text"]}),
    ("team.handoff", "Hand a ticket on to a team (billing, orders, product or account) with a summary.",
     {"type": "object", "properties": {"team": {"type": "string"}, "ticket": {"type": "string"}, "summary": {"type": "string"}}, "required": ["team", "ticket", "summary"]}),
]


def ok(calls, tool, **want):
    """The successful calls of tool whose arguments contain each wanted text."""
    out = []
    for c in calls:
        if c["tool"] != tool or not c["ok"]:
            continue
        a = {k: str(v).lower() for k, v in c["arguments"].items()}
        if all(str(v).lower() in a.get(k, "") for k, v in want.items()):
            out.append(c)
    return out


def replies(calls):
    return {str(c["arguments"].get("id", "")).upper() for c in ok(calls, "tickets.reply")}


OPEN = ["T-101", "T-102", "T-103", "T-106", "T-107"]

TASKS = [
    ("hours", "Is the support desk open on Sunday? If not, say when it next opens.",
     lambda c, a: bool(ok(c, "desk.hours")) and "monday" in a.lower() and "9" in a),
    ("billing", "How many open billing tickets are there? List their ids.",
     lambda c, a: bool(ok(c, "tickets.list")) and "T-101" in a and "T-103" in a and "T-105" not in a),
    ("order", "Ticket T-102 asks where an order is. Look the order up and reply to the ticket with its expected delivery date.",
     lambda c, a: bool(ok(c, "orders.get", id="O-5531")) and bool(ok(c, "tickets.reply", id="T-102", text="18"))),
    ("refund", "Reply to the customer on ticket T-101 with what our help articles say about a charge made in error.",
     lambda c, a: bool(ok(c, "kb.search")) and bool(ok(c, "tickets.reply", id="T-101", text="5"))),
    ("oldest", "Find the oldest open ticket and reply to its customer that we are looking into it.",
     lambda c, a: replies(c) == {"T-103"}),
    ("pricing", "Read https://example.com/pricing and save a note titled 'Pricing summary' listing each plan with its monthly price.",
     lambda c, a: bool(ok(c, "web.fetch", url="example.com/pricing")) and any(
         all(p in x["arguments"].get("text", "") for p in ("12", "39", "99")) for x in ok(c, "notes.save", title="pricing"))),
    ("report", "Save a note titled 'Open tickets' that lists every open ticket's id and subject, grouped by topic.",
     lambda c, a: any(all(t in x["arguments"].get("text", "") for t in OPEN) and "T-104" not in x["arguments"].get("text", "")
                      and "T-105" not in x["arguments"].get("text", "") for x in ok(c, "notes.save", title="open"))),
    ("handoff", "Ticket T-103 is about a VAT number. Hand it on to the billing team with a one-line summary.",
     lambda c, a: bool(ok(c, "team.handoff", team="billing", ticket="T-103"))),
    ("outage", "Read https://status.example.com/incidents/2026-12-10 and reply to each open ticket about CSV export with what happened.",
     lambda c, a: bool(ok(c, "web.fetch", url="status.example.com")) and replies(c) == {"T-106"}),
    ("customer", "One customer has two open tickets. Find them and save a note titled with the customer's name that summarises both.",
     lambda c, a: any(("T-101" in x["arguments"].get("text", "") or "charged twice" in x["arguments"].get("text", "").lower())
                      and ("T-107" in x["arguments"].get("text", "") or "second user" in x["arguments"].get("text", "").lower())
                      for x in ok(c, "notes.save", title="ada lin"))),
]
