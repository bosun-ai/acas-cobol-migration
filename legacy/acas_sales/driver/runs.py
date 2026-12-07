"""The invoice runs: printing (sl930, menu T option 7), the proof (sl050, menu F) and posting (sl055 + sl060, menu G).

Each run prints a report through the lpr stand-in into the driver's spool; the report is returned as structured
data. Printed reports carry the wall-clock time in places (the invoice header); those fields are left out.
"""
from __future__ import annotations

import re

from sales import (CR, PRESS_RETURN, Refused, Terminal, choose, message_lines, print_job, refusal,
                   settled_outcome, spooled)
from printouts import parse_posting, parse_printed_invoices, parse_proof

INVOICING_MENU = (5, 43)


def _new_jobs(before: list[str]) -> list[list[str]]:
    return [print_job(name) for name in spooled() if name not in before]


def _back_at_menu(t: Terminal):
    t.wait(lambda s: s.shows("Sales Ledger System Menu") and s.cursor == (6, 44), "the Sales Ledger menu")


def _answer(t: Terminal):
    """Return at a "note the error" prompt, then wait for the program to move on."""
    at, mark = t.cursor, t.received
    t.send(CR)
    t.wait(lambda s: s.received != mark and s.cursor != at, "the program to go on")


# ------------------------------------------------------------------------------------------------
# Printing invoices (sl930)
# ------------------------------------------------------------------------------------------------


def print_invoices(t: Terminal, given: dict) -> dict:
    """Print every invoice not yet printed (P); nothing is asked about amended ones (N)."""
    if given:
        raise ValueError("print_invoices takes no inputs")
    choose(t, "T", lambda s: s.cursor == INVOICING_MENU, "the invoicing menu")
    before = spooled()
    mark = len(t.shown)
    if settled_outcome(t, "7", {"print": lambda s: s.cursor == (7, 44),
                                "refused": lambda s: s.cursor == PRESS_RETURN}, "invoice printing") == "refused":
        shown = t.since(mark)
        t.send(CR)
        t.at(*INVOICING_MENU, "the invoicing menu")
        t.send("9")
        _back_at_menu(t)
        raise refusal(shown, "PRINT_REFUSED")
    t.send(CR)
    t.at(9, 38, "the amended invoices question")
    t.send(CR)
    t.at(*INVOICING_MENU, "the invoicing menu")
    t.send("9")
    _back_at_menu(t)
    return {"invoices": [i for job in _new_jobs(before) for i in parse_printed_invoices(job)]}


# ------------------------------------------------------------------------------------------------
# The proof (sl050)
# ------------------------------------------------------------------------------------------------


def invoice_proof(t: Terminal, given: dict) -> dict:
    if given:
        raise ValueError("invoice_proof takes no inputs")
    before = spooled()
    mark = len(t.shown)
    outcome = choose(t, "F", lambda s: "printed" if len(spooled()) > len(before) and s.cursor == (6, 44)
                     else "nothing" if s.shows("SL120") else
                     "refused" if s.cursor == PRESS_RETURN else None, "the proof report")
    if outcome != "printed":
        shown = t.since(mark) + [line for line in message_lines(t, 5) if "SL120" in line]
        t.send(CR)
        _back_at_menu(t)
        raise refusal(list(dict.fromkeys(shown)), "NOTHING_TO_PROOF")
    jobs = _new_jobs(before)
    return parse_proof(jobs[-1])


# ------------------------------------------------------------------------------------------------
# Posting (sl055 extracts the proofed invoices, sl060 posts them)
# ------------------------------------------------------------------------------------------------


def post_invoices(t: Terminal, given: dict) -> dict:
    """G: sl055 runs unattended (its errors wait for Return), then sl060 asks "OK to post" and is answered with
    `confirm` (default "YES"). sl055's errors do not stop sl060: the menu goes on to it either way."""
    unknown = set(given) - {"confirm"}
    if unknown:
        raise ValueError(f"unknown input {sorted(unknown)[0]}")
    confirm = given.get("confirm", "YES")
    if not isinstance(confirm, str) or len(confirm) > 3:
        raise ValueError("confirm takes up to 3 characters")
    before = spooled()
    mark = len(t.shown)
    said = []
    t.send("G")
    while True:
        outcome = t.wait(lambda s: "ask" if s.cursor == (8, 55) and s.shows("OK to post") else
                         "menu" if s.shows("Sales Ledger System Menu") and s.cursor == (6, 44) else
                         "error" if s.cursor[0] == 24 and s.shows("SL0") or s.cursor == PRESS_RETURN else None,
                         "sl060's question")
        if outcome != "error":
            break
        said += [line for line in message_lines(t, 23, 24) if re.match(r"S[LT]\d{3}|[A-Z]-\d{3}", line)]
        _answer(t)
    if outcome == "ask":
        t.send(confirm.ljust(3) + CR)
        while True:
            outcome = t.wait(lambda s: "menu" if s.shows("Sales Ledger System Menu") and s.cursor == (6, 44) else
                             "error" if s.cursor[0] in (23, 24) and (s.shows("SL002") or s.shows("SL003")
                                                                    or s.cursor == PRESS_RETURN) else None,
                             "the posting to finish")
            if outcome == "menu":
                break
            said += message_lines(t, 23, 24)
            _answer(t)
    messages = list(dict.fromkeys(t.since(mark) + said))
    jobs = _new_jobs(before)
    posting = parse_posting(jobs[-1]) if jobs else None
    if posting is None and messages:
        raise refusal(messages, "NOT_POSTED")
    return {"messages": messages, "posting": posting}


__all__ = ["Refused", "invoice_proof", "parse_posting", "parse_printed_invoices", "parse_proof", "post_invoices",
           "print_invoices"]
