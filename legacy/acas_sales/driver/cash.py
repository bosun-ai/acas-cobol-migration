"""Cash: payment entry (sl080, menu H), the payment proof (sl090 + sl095, menu J), cash posting (sl100, menu K),
statements (sl110, menu O) and the aged debtors report (sl115 + sl120, menu Q).

A payment is entered against one customer: its value, then for each open invoice (oldest first) the amount
appropriated to it, offered as what is outstanding (or what is left of the payment). An invoice paid short within
its prompt-pay days asks whether the deduction is taken (Y/N).
"""
from __future__ import annotations

import re

import fields
from invoices import Stuck
from printouts import parse_aged_debtors, parse_cash_posting, parse_payment_proof, parse_statements
from sales import (CR, ESC, PRESS_RETURN, Refused, Terminal, choose, refusal, settled_outcome, spooled, print_job,
                   uk_date)
from screens import amount

ENTRY_DATE, ACCOUNT, VALUE, FURTHER = (5, 51), (5, 72), (7, 49), (16, 61)
UNAPPLIED_QUESTION = (16, 66)
PAID, SETTLED = 46, 65
ALIGNED = (20, 44)


def _back_at_menu(t: Terminal):
    t.wait(lambda s: s.shows("Sales Ledger System Menu") and s.cursor == (6, 44), "the Sales Ledger menu")


def _refused_at_start(t: Terminal, key: str, ready, what: str) -> None:
    """Pick a menu letter; when the program refuses to start (maps99 message, Press Return), answer it, and the
    next program of the same menu entry when that refuses too (sl115 runs before sl110 and sl120)."""
    mark = len(t.shown)
    state = choose(t, key, lambda s: "ready" if ready(s) else "refused" if s.cursor == PRESS_RETURN else None, what)
    while state == "refused":
        state = settled_outcome(t, CR, {
            "menu": lambda s: s.shows("Sales Ledger System Menu") and s.cursor == (6, 44),
            "refused": lambda s: s.cursor == PRESS_RETURN,          # the next program says it too
            "ready": ready}, what)
    if state == "menu":
        raise refusal(list(dict.fromkeys(t.since(mark))), "NOT_AVAILABLE")


def _leave_entry(t: Terminal):
    """From the account field: a blank account goes back to the date, Escape there ends payment entry."""
    t.send(" " * 7 + CR)
    t.at(*ENTRY_DATE, "the payment date")
    t.send(ESC)
    _back_at_menu(t)


def parse_appropriation(row: str) -> dict | None:
    m = re.match(r"^\s*(\d+)\s+(\d\d/\d\d/\d{4})\s+(\S+)\s+(\S+)?\s*(\S+)?\s*(.*)$", row)
    if not m:
        return None
    paid = row.ljust(80)[PAID - 1:PAID + 9].strip()
    return {"invoice": int(m.group(1)), "date": f"{m.group(2)[6:]}-{m.group(2)[3:5]}-{m.group(2)[:2]}",
            "outstanding": amount(row.ljust(80)[20:30]), "deductible": amount(row.ljust(80)[34:43]),
            "paid": amount(paid), "note": row.ljust(80)[SETTLED - 1:].strip().strip(".") or None}


def enter_payment(t: Terminal, given: dict) -> dict:
    unknown = set(given) - {"date", "customer", "amount", "allocations", "takeDeduction", "useUnapplied"}
    if unknown:
        raise ValueError(f"unknown payment field {sorted(unknown)[0]}")
    allocations = list(given.get("allocations", []))
    _refused_at_start(t, "H", lambda s: s.cursor == ENTRY_DATE, "payment entry")
    keys = fields.uk_date(given["date"], "date") if "date" in given else ""
    if settled_outcome(t, keys + CR, {"account": lambda s: s.cursor == ACCOUNT,
                                      "again": lambda s: s.cursor == ENTRY_DATE}, "the account field",
                       quiet=("again",)) == "again":
        t.send(ESC)
        _back_at_menu(t)
        raise Refused("INVALID_DATE", "")
    customer = given.get("customer")
    outcome = settled_outcome(t, fields.text(customer, "customer", 7) + CR, {
        "value": lambda s: s.cursor == VALUE,
        "unapplied": lambda s: s.cursor == UNAPPLIED_QUESTION,
        "again": lambda s: s.cursor == ACCOUNT,
    }, "the payment value", quiet=("again",))
    if outcome == "again":                           # sl080 asks again without a word
        _leave_entry(t)
        raise Refused("CUSTOMER_NOT_FOUND", "")
    if outcome == "unapplied":
        use = given.get("useUnapplied", False)
        t.send(("Y" if use else "N") + CR)
        t.at(*VALUE, "the payment value")
    balance = amount(t.row(10).ljust(80)[18:30])
    outcome = settled_outcome(t, fields.money(given.get("amount"), "amount", 7) + CR, {
        "appropriate": lambda s: s.cursor[1] == PAID and s.cursor[0] >= 14,
        "further": lambda s: s.cursor == FURTHER,
        "account": lambda s: s.cursor == ACCOUNT,
    }, "the appropriation")
    if outcome == "account":                         # a zero payment goes back to the account
        _leave_entry(t)
        raise Refused("ZERO_PAYMENT", "")
    batch = re.search(r"Batch \[\s*([\d/]+)\]", t.row(7))
    lines = []
    while outcome != "further":
        row, col = t.cursor
        if col == PAID:
            line = parse_appropriation(t.row(row))
            keys = fields.money(allocations.pop(0), "allocation", 7) if allocations else ""
            if line:
                lines.append(line | ({"paid": amount(keys)} if keys else {}))
        else:                                         # the deduction question for a short payment
            keys = "Y" if given.get("takeDeduction", True) else "N"
        outcome = settled_outcome(t, keys + CR, {
            "further": lambda s: s.cursor == FURTHER,
            "next": lambda s: s.cursor != (row, col) and s.cursor[1] in (PAID, SETTLED) and s.cursor[0] >= 14,
            "again": lambda s: s.cursor == (row, col),
        }, "the next appropriation", quiet=("again",))
        if outcome == "again" and col == PAID:        # sl080 flashes "Payment Too High", repaints the line, asks
            raise Stuck("PAYMENT_TOO_HIGH", "Payment Too High")   # again until the amount fits the payment
    totals = re.search(r"Batch Total -\s+(\S+)", t.row(10))
    t.send("N" + CR)
    _back_at_menu(t)
    return {"batch": batch.group(1) if batch else None, "customer": customer, "balanceBefore": balance,
            "batchTotal": totals.group(1) if totals else None, "appropriations": lines}


def _printed(t: Terminal, key: str, what: str, ready_question=None, confirm: str = "YES") -> list[str]:
    """Run a report or posting from the menu and return its print job; refusals as ACAS shows them."""
    before = spooled()
    mark = len(t.shown)
    t.send(key)
    while True:
        outcome = t.wait(lambda s: "menu" if s.shows("Sales Ledger System Menu") and s.cursor == (6, 44) else
                         "question" if ready_question and s.cursor == ready_question else
                         "refused" if s.cursor == PRESS_RETURN else None, what)
        if outcome == "question":
            t.send(confirm.ljust(3) + CR)
            ready_question = None
            continue
        if outcome == "refused":
            shown = t.since(mark)
            t.send(CR)
            _back_at_menu(t)
            raise refusal(shown, "NOT_AVAILABLE")
        break
    jobs = [name for name in spooled() if name not in before]
    if not jobs:
        raise refusal(t.since(mark), "NOTHING_PRINTED")
    return print_job(jobs[-1])


def payment_proof(t: Terminal, given: dict) -> dict:
    if given:
        raise ValueError("payment_proof takes no inputs")
    return parse_payment_proof(_printed(t, "J", "the payment proof"))


def post_payments(t: Terminal, given: dict) -> dict:
    """K: sl100 asks "OK to Post Payment Transactions", answered with `confirm` (default "YES")."""
    confirm = given.get("confirm", "YES")
    if set(given) - {"confirm"} or not isinstance(confirm, str) or len(confirm) > 3:
        raise ValueError("post_payments takes only confirm, up to 3 characters")
    return parse_cash_posting(_printed(t, "K", "the cash posting", (12, 56), confirm))


def aged_debtors(t: Terminal, given: dict) -> dict:
    """Q: the aged debtors report for every account (blank account and value), dated the business date."""
    if given:
        raise ValueError("aged_debtors takes no inputs")
    before = spooled()
    _refused_at_start(t, "Q", lambda s: s.cursor == ENTRY_DATE, "the aged debtors report")
    for at in (ENTRY_DATE, (6, 51), (7, 50)):
        t.at(*at, "the report selection")
        t.send(CR)
    _back_at_menu(t)
    jobs = [name for name in spooled() if name not in before]
    return parse_aged_debtors(print_job(jobs[-1]) if jobs else [])


def statement(t: Terminal, given: dict) -> dict:
    """O: statements dated the business date for the accounts matching `account` (blank: every account), with
    up to two message lines."""
    unknown = set(given) - {"account", "message1", "message2"}
    if unknown:
        raise ValueError(f"unknown statement input {sorted(unknown)[0]}")
    typed = {name: fields.text(given.get(name), name, width).rstrip()
             for name, width in (("account", 7), ("message1", 64), ("message2", 64))}
    before = spooled()
    _refused_at_start(t, "O", lambda s: s.cursor == ENTRY_DATE, "statement production")
    for at, keys in ((ENTRY_DATE, ""), ((6, 54), typed["account"]), ((7, 52), ""),
                     ((18, 15), typed["message1"]), ((19, 15), typed["message2"])):
        t.at(*at, "the statement selection")
        t.send(keys + CR)
    while t.wait(lambda s: "menu" if s.shows("Sales Ledger System Menu") and s.cursor == (6, 44) else
                 "aligned?" if s.cursor == ALIGNED else None, "the statements") == "aligned?":
        t.send("Y" + CR)                              # "Statement correctly aligned.... (Y/N)": yes
        t.wait(lambda s: s.cursor != ALIGNED, "the statements to go on")
    jobs = [name for name in spooled() if name not in before]
    return {"statements": parse_statements(print_job(jobs[-1]) if jobs else [])}


__all__ = ["aged_debtors", "enter_payment", "parse_appropriation", "payment_proof", "post_payments", "statement",
           "uk_date"]
