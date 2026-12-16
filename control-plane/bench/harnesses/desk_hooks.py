# A support desk's tools as webhook tools for the trial system, with fixed
# data, outside pages included as fixed copies. Every call is appended to
# calls.jsonl with its run, tool, arguments and whether it worked.
import http.server, json, os, sys

HERE = os.path.dirname(os.path.abspath(__file__))
LOG = os.path.join(HERE, "results", "calls.jsonl")

TICKETS = {
    "T-101": {"customer": "Ada Lin", "subject": "Charged twice for March", "topic": "billing", "status": "open", "opened": "2026-12-01"},
    "T-102": {"customer": "Ravi Shah", "subject": "Where is my order O-5531?", "topic": "orders", "status": "open", "opened": "2026-12-09"},
    "T-103": {"customer": "Mia Torres", "subject": "Invoice shows wrong VAT number", "topic": "billing", "status": "open", "opened": "2026-11-28"},
    "T-104": {"customer": "Jon Park", "subject": "Export to CSV fails", "topic": "product", "status": "closed", "opened": "2026-11-20"},
    "T-105": {"customer": "Lee Wong", "subject": "Refund for unused seats", "topic": "billing", "status": "closed", "opened": "2026-12-03"},
    "T-106": {"customer": "Sara Kim", "subject": "Export to CSV fails again", "topic": "product", "status": "open", "opened": "2026-12-10"},
    "T-107": {"customer": "Ada Lin", "subject": "Cannot add a second user", "topic": "account", "status": "open", "opened": "2026-12-11"},
}
ORDERS = {
    "O-5531": {"customer": "Ravi Shah", "status": "shipped", "shipped": "2026-12-08", "carrier": "DHL", "expected_delivery": "2026-12-18"},
    "O-5532": {"customer": "Sara Kim", "status": "processing", "expected_delivery": "2026-12-22"},
}
ARTICLES = [
    {"id": "KB-7", "title": "Refunds", "text": "A charge made in error is refunded in full within 5 working days, to the card it was made on."},
    {"id": "KB-9", "title": "Passwords", "text": "A password is reset from the sign-in page; the link lasts one hour."},
    {"id": "KB-12", "title": "VAT numbers", "text": "A VAT number is changed under Billing > Details; new invoices carry it."},
    {"id": "KB-15", "title": "Users", "text": "A second user is added under Settings > Team. The Starter plan allows one user; Team allows up to 10."},
]
PAGES = {
    "https://example.com/pricing": "Pricing. Starter: $12 a month, one user. Team: $39 a month, up to 10 users. Business: $99 a month, unlimited users and single sign-on. Prices exclude VAT.",
    "https://status.example.com/incidents/2026-12-10": "Incident, 10 December 2026. Export to CSV failed for all customers from 08:00 to 14:30 UTC after a faulty release. It was fixed at 14:30 UTC by rolling the release back. No data was lost; exports can be run again now.",
}
HOURS = {"monday": "9:00-17:30", "tuesday": "9:00-17:30", "wednesday": "9:00-17:30", "thursday": "9:00-17:30",
         "friday": "9:00-16:00", "saturday": "closed", "sunday": "closed"}
TEAMS = ["billing", "orders", "product", "account"]


def norm_id(v):
    return str(v or "").strip().upper()


def call(tool, a):
    """The tool's answer, or (error,) for a call that cannot be done."""
    if tool == "desk.hours":
        day = str(a.get("day", "")).strip().lower()
        return {"day": day, "hours": HOURS[day]} if day in HOURS else ("no such day: %r; give a day of the week" % a.get("day"),)
    if tool == "tickets.list":
        st, tp = a.get("status") or "any", a.get("topic")
        rows = [dict(id=k, **v) for k, v in TICKETS.items() if (st == "any" or v["status"] == st) and (not tp or v["topic"] == tp)]
        return {"tickets": sorted(rows, key=lambda r: r["opened"], reverse=True)}
    if tool == "tickets.get":
        t = TICKETS.get(norm_id(a.get("id")))
        return dict(id=norm_id(a.get("id")), **t) if t else ("no ticket %r" % a.get("id"),)
    if tool == "tickets.reply":
        if norm_id(a.get("id")) not in TICKETS:
            return ("no ticket %r" % a.get("id"),)
        if not str(a.get("text", "")).strip():
            return ("the reply has no text",)
        return {"sent": True, "id": norm_id(a.get("id"))}
    if tool == "kb.search":
        words = [w for w in str(a.get("query", "")).lower().split() if len(w) > 2]
        hits = [x for x in ARTICLES if any(w in (x["title"] + " " + x["text"]).lower() for w in words)]
        return {"articles": hits}
    if tool == "orders.get":
        o = ORDERS.get(norm_id(a.get("id")))
        return dict(id=norm_id(a.get("id")), **o) if o else ("no order %r" % a.get("id"),)
    if tool == "web.fetch":
        url = str(a.get("url", "")).strip().rstrip("/")
        return {"url": url, "text": PAGES[url]} if url in PAGES else ("could not fetch %r" % a.get("url"),)
    if tool == "notes.save":
        if not str(a.get("title", "")).strip() or not str(a.get("text", "")).strip():
            return ("a note needs a title and a text",)
        return {"saved": True, "title": a["title"]}
    if tool == "team.handoff":
        if str(a.get("team", "")).lower() not in TEAMS:
            return ("no team %r; the teams are %s" % (a.get("team"), ", ".join(TEAMS)),)
        if norm_id(a.get("ticket")) not in TICKETS:
            return ("no ticket %r" % a.get("ticket"),)
        return {"handed_on": True, "team": a["team"].lower(), "ticket": norm_id(a.get("ticket"))}
    return ("no tool %r" % tool,)


class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)) or b"{}")
        tool, args = body.get("tool", ""), body.get("arguments") or {}
        out = call(tool, args)
        ok = not isinstance(out, tuple)
        with open(LOG, "a") as f:
            f.write(json.dumps({"run": body.get("run_id"), "tool": tool, "arguments": args, "ok": ok}) + "\n")
        data = json.dumps(out if ok else {"error": out[0]}).encode()
        self.send_response(200 if ok else 422)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *a):
        pass


http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1]) if len(sys.argv) > 1 else 18998), H).serve_forever()
