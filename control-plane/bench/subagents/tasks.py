# RFC 0067 step 4: five tasks that split into three pieces and one result,
# each checked from every call the run and its subagents made.

def saved(calls, *words, tool="notes.save", **want):
    """A successful call of tool whose text holds every word (any case)."""
    for c in calls:
        if c["tool"] != tool or not c["ok"]:
            continue
        a = c["arguments"]
        if any(str(a.get(k, "")).upper() != v for k, v in want.items()):
            continue
        text = " ".join(str(v) for v in a.values()).lower()
        if all(w.lower() in text for w in words):
            return True
    return False


TASKS = [
    ("briefing",
     "Find three facts: the monthly price of the Team plan (page https://example.com/pricing), the time the export incident was fixed "
     "(page https://status.example.com/incidents/2026-12-10), and how long a refund takes (the help articles). "
     "Then save one note titled Briefing with all three.",
     lambda calls: saved(calls, "39", "14:30", "5")),
    ("tickets",
     "Read tickets T-101, T-103 and T-107. Then save one note titled Open tickets that names each ticket's customer and subject.",
     lambda calls: saved(calls, "Lin", "Torres", "charged twice", "VAT", "second user")),
    ("deliveries",
     "Find the expected delivery date of order O-5531, of order O-5532, and the desk's opening hours on friday. "
     "Then save one note titled Deliveries with both dates and the friday hours.",
     lambda calls: saved(calls, "18", "22", "16:00")),
    ("how-to",
     "Find in the help articles how a customer resets a password, how they change their VAT number, and how they add a second user. "
     "Then save one note titled How to with the three answers.",
     lambda calls: saved(calls, "sign-in", "billing", "team")),
    ("hours",
     "Find the desk's opening hours on monday, on friday and on saturday. "
     "Then reply to ticket T-106 telling the customer when the desk is open on those three days.",
     lambda calls: saved(calls, "17:30", "16:00", "closed", tool="tickets.reply", id="T-106")),
]
