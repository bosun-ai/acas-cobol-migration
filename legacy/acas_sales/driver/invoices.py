"""Invoices: entry (sl910, menu D), amendment and read-back (sl920, menu E).

With the stock link on, an invoice line takes a stock item (its stock number, or an abbreviated code of up to 7
characters), a quantity, a discount and a VAT code; the price is the item's retail price and cannot be changed.
The totals screen then takes the payment days, carriage and its VAT and, for an account invoice of a customer with
late charges, the late charge (net / 10, at least 4.00) and its days. Storing the invoice writes its lines and takes
the quantities off stock with an audit record each.
"""
from __future__ import annotations

import re

import fields
from sales import (CR, ESC, Refused, Terminal, choose, iso_from_uk, message_lines, refusal,
                   settled_outcome)
from screens import (DESCRIPTION, DISCOUNT, PRODUCT, QUANTITY, VAT, bracketed, parse_line,
                     parse_totals)

FIRST_LINE, LAST_LINE = 16, 22
TYPES = {1: "receipt", 2: "account", 3: "credit note", 4: "pro-forma"}


class Stuck(Refused):
    """A refusal the screen offers no way out of: the operator's terminal is closed without leaving ACAS."""


# ------------------------------------------------------------------------------------------------
# Reading the screen
# ------------------------------------------------------------------------------------------------


def _at_product(s) -> bool:
    return s.cursor[1] == PRODUCT and FIRST_LINE <= s.cursor[0] <= LAST_LINE


# ------------------------------------------------------------------------------------------------
# Lines (shared by entry and amendment)
# ------------------------------------------------------------------------------------------------
def _type_line(t: Terminal, line: dict, n: int, existing: dict | None = None) -> dict:
    """Type one line from its product field; returns the line as shown, refuses as ACAS does."""
    unknown = set(line) - {"item", "quantity", "discount", "vat"}
    if unknown:
        raise ValueError(f"unknown line field {sorted(unknown)[0]}")
    row = t.cursor[0]
    keys = fields.text(line["item"], "item", 13) if "item" in line else ""
    mark = len(t.shown)
    outcome = settled_outcome(t, keys + CR, {
        "quantity": lambda s: s.cursor == (row, QUANTITY),
        "error": lambda s: s.cursor[0] == 24 and s.shows("SL006"),
        "not on file": lambda s: s.cursor == (row, PRODUCT) and "Not on File" in bracketed(s.row(row), DESCRIPTION),
    }, f"line {n}: the quantity")
    if outcome == "not on file":
        raise refusal(["Not on File"], "ITEM_NOT_ON_FILE")
    if outcome == "error":
        raise Stuck(*_coded(t.since(mark) + message_lines(t, 23, 24), "STOCK_READ_ERROR"))
    shown_quantity = bracketed(t.row(row), QUANTITY)
    keys = fields.digits(line["quantity"], "quantity", 5) if "quantity" in line else ""
    size_errors = t.screen.size_errors
    outcome = settled_outcome(t, keys + CR, {
        "discount": lambda s: s.cursor == (row, DISCOUNT),
        "description": lambda s: s.cursor == (row, DESCRIPTION),
        "again": lambda s: s.cursor == (row, QUANTITY),
    }, f"line {n}: the discount", quiet=("again",))
    if outcome == "description":                     # a zero quantity goes back to the description
        raise Stuck("ZERO_QUANTITY", "")
    if outcome == "again":
        now = bracketed(t.row(row), QUANTITY)
        if "SizEr" in t.row(row) or t.screen.size_errors > size_errors:
            raise Stuck("SizEr", "SizEr")
        if existing is not None and now == shown_quantity:
            raise Stuck("AMEND_QUANTITY_LOOP", now)   # sl920 keeps putting the old quantity back
        raise Stuck("QUANTITY_ABOVE_STOCK_HELD", now)    # sl910 puts the stock held in its place
    keys = fields.rate(line["discount"], "discount") if "discount" in line else ""
    t.send(keys + CR)
    t.at(row, VAT, f"line {n}: the VAT code")
    keys = fields.digits(line["vat"], "vat", 1) if "vat" in line else ""
    outcome = settled_outcome(t, keys + CR, {
        "next": lambda s: _at_product(s) and s.cursor != (row, PRODUCT) or s.cursor == (FIRST_LINE, PRODUCT),
        "again": lambda s: s.cursor == (row, VAT),
    }, f"line {n}: the next line", quiet=("again",))
    if outcome == "again":
        raise Stuck("VAT_CODE_REJECTED", bracketed(t.row(row), VAT))
    return parse_line(t.row(row))


def _coded(messages: list[str], fallback: str) -> tuple[str, str]:
    r = refusal(list(dict.fromkeys(messages)), fallback)
    return r.code, r.message


# ------------------------------------------------------------------------------------------------
# Totals and storing
# ------------------------------------------------------------------------------------------------
TOTAL_FIELDS = {          # cursor -> (input name, typed form)
    (14, 72): ("days", lambda v: fields.digits(v, "days", 2)),
    (15, 26): ("extra", lambda v: fields.money(v, "extra", 7)),
    (15, 41): ("extraVat", lambda v: fields.money(v, "extraVat", 6)),
    (16, 26): ("carriage", lambda v: fields.money(v, "carriage", 7)),
    (16, 41): ("carriageVat", lambda v: fields.money(v, "carriageVat", 6)),
    (17, 26): ("lateCharge", lambda v: fields.money(v, "lateCharge", 7)),
    (17, 72): ("lateChargeDays", lambda v: fields.digits(v, "lateChargeDays", 2)),
}


def _totals(t: Terminal, given: dict, confirm_at: tuple[int, int]) -> dict:
    """Answer the totals screen field by field until the confirmation; returns the totals last shown."""
    seen = {}
    while True:
        outcome = t.wait(lambda s: "confirm" if s.cursor == confirm_at else
                         "field" if s.cursor in TOTAL_FIELDS else None, "the totals screen")
        if outcome == "confirm":
            return parse_totals(seen)
        seen = {r: t.row(r) for r in range(14, 20)}
        name, typed = TOTAL_FIELDS[t.cursor]
        at = t.cursor
        mark = t.received
        t.send((typed(given[name]) if name in given else "") + CR)
        t.wait(lambda s: s.received != mark and s.cursor != at, f"the field after {name}")


def _store(t: Terminal, confirm_at: tuple[int, int], further_at: tuple[int, int]) -> list[str]:
    """Y at the confirmation, then answer any write error (Note Details & Hit Return); returns what was said."""
    mark = len(t.shown)
    said = []
    t.send("Y" + CR)
    while True:
        outcome = t.wait(lambda s: "done" if s.cursor == further_at else
                         "error" if s.cursor[0] == 24 and s.cursor != further_at and (
                             s.shows("SL006") or s.shows("Press Return")) else None, "the invoice to be stored")
        if outcome == "done":
            return list(dict.fromkeys(t.since(mark) + said))
        said += [line for line in message_lines(t, 23, 24)]
        t.send(CR)
        t.wait(lambda s: s.cursor[0] != 24 or s.cursor == further_at, "the next prompt")


# ------------------------------------------------------------------------------------------------
# sl910: entry
# ------------------------------------------------------------------------------------------------
def enter(t: Terminal, given: dict) -> dict:
    unknown = set(given) - {"date", "customer", "reference", "order", "type", "creditFor", "lines",
                            "abortOnWarning"} - {name for name, _ in TOTAL_FIELDS.values()}
    if unknown:
        raise ValueError(f"unknown invoice field {sorted(unknown)[0]}")
    lines = given.get("lines", [])
    if not isinstance(lines, list) or not all(isinstance(line, dict) for line in lines):
        raise ValueError("lines takes a list of lines")
    choose(t, "D", lambda s: s.cursor == (5, 49), "the invoice date")
    try:
        result = _enter(t, given, lines)
    except Stuck:
        raise
    except Refused:
        _leave_entry(t)
        raise
    return result


def _leave_entry(t: Terminal):
    """From a header field or a line's product field back to the menu: Esc (twice when in the lines)."""
    for _ in range(3):
        t.send(ESC)
        if t.wait(lambda s: "menu" if s.shows("Sales Ledger System Menu") and s.cursor == (6, 44)
                  else "date" if s.cursor == (5, 49) else None, "the menu") == "menu":
            return


def _enter(t: Terminal, given: dict, lines: list[dict]) -> dict:
    keys = fields.uk_date(given["date"], "date") if "date" in given else ""
    if settled_outcome(t, keys + CR, {"customer": lambda s: s.cursor == (6, 52),
                                      "again": lambda s: s.cursor == (5, 49)},
                       "the customer field", quiet=("again",)) == "again":
        raise Refused("INVALID_DATE", bracketed(t.row(5), 49))
    outcome = settled_outcome(t, fields.text(given.get("customer"), "customer", 7) + CR, {
        "reference": lambda s: s.cursor == (6, 69),
        "no such customer": lambda s: s.cursor == (6, 52) and s.shows("No such Customer"),
    }, "the reference field")
    if outcome == "no such customer":
        t.send(" " * 7 + CR)                          # a blank customer ends entry
        t.wait(lambda s: s.shows("Sales Ledger System Menu"), "the menu")
        raise Refused("NO_SUCH_CUSTOMER", "No such Customer")
    invoice = int(bracketed(t.row(7), 51))
    customer = bracketed(t.row(6), 52).strip()
    t.send(fields.text(given.get("reference"), "reference", 10) + CR)
    t.at(7, 69, "the order field")
    t.send(fields.text(given.get("order"), "order", 10) + CR)
    t.at(10, 7, "the type field")
    kind = given.get("type", 2)
    outcome = settled_outcome(t, fields.digits(kind, "type", 1) + CR, {
        "lines": lambda s: s.cursor == (FIRST_LINE, PRODUCT),
        "warning": lambda s: s.cursor == (22, 80),
        "credit": lambda s: s.cursor == (12, 22),
        "header": lambda s: s.cursor == (5, 49),
        "again": lambda s: s.cursor == (10, 7),
    }, "the invoice lines", quiet=("again",))
    if outcome == "header":
        raise Refused("TYPE_ZERO_RESTARTS", "")
    if outcome == "again":
        raise Stuck("TYPE_REJECTED", bracketed(t.row(10), 7))
    if outcome == "credit":
        raise Stuck("CREDIT_NOTES_NOT_DRIVEN", "")
    warnings = []
    if outcome == "warning":
        warnings = re.findall(r"[A-Z][A-Za-z ]+ <<<", " ".join(t.row(r) for r in (16, 17, 18)))
        abort = given.get("abortOnWarning", False)
        t.send(("1" if abort else "") + CR)
        if abort:
            t.wait(lambda s: s.shows("Sales Ledger System Menu"), "the menu")
            raise Refused("ABORTED_ON_WARNING", " / ".join(warnings))
        t.at(FIRST_LINE, PRODUCT, "the first invoice line")
    shown_lines = []
    for n, line in enumerate(lines, 1):
        shown_lines.append(_type_line(t, line, n))
    outcome = settled_outcome(t, " " * 13 + CR, {
        "totals": lambda s: s.cursor in TOTAL_FIELDS or s.cursor == (19, 77),
        "further": lambda s: s.cursor == (24, 60),
    }, "the totals")
    if outcome == "further":
        t.send("N" + CR)
        t.wait(lambda s: s.shows("Sales Ledger System Menu"), "the menu")
        raise Refused("NO_LINES", "")
    totals = _totals(t, given, (19, 77))
    said = _store(t, (19, 77), (24, 60))
    t.send("N" + CR)
    _back_at_menu(t)
    if said:
        raise refusal(said, "INVOICE_NOT_STORED")
    return {"invoice": invoice, "customer": customer, "type": TYPES.get(kind), "lines": shown_lines,
            "warnings": warnings} | totals


def _back_at_menu(t: Terminal):
    t.wait(lambda s: s.shows("Sales Ledger System Menu") and s.cursor == (6, 44), "the menu")


# ------------------------------------------------------------------------------------------------
# sl920: amendment and read-back
# ------------------------------------------------------------------------------------------------
def _find(t: Terminal, number) -> None:
    choose(t, "E", lambda s: s.cursor == (7, 51), "the invoice number")
    mark = len(t.shown)
    outcome = settled_outcome(t, fields.digits(number, "invoice", 8) + CR, {
        "found": lambda s: s.cursor == (5, 50),
        "refused": lambda s: s.cursor == (7, 51) and (s.shows("SL194") or s.shows("SL195")),
    }, "the invoice")
    if outcome == "refused":
        shown = [line for line in t.since(mark) + message_lines(t, 16) if "SL19" in line]
        t.send("0" * 8 + CR)                          # no number leaves the amendment
        _back_at_menu(t)
        raise refusal(list(dict.fromkeys(shown)), "INVOICE_NOT_FOUND")


def _header(t: Terminal, given: dict) -> dict:
    """Date, customer, reference, order: each typed when given, else kept with Return."""
    header = {}
    for name, at, typed, nxt in (
            ("date", (5, 50), lambda v: fields.uk_date(v, "date"), (6, 53)),
            ("customer", (6, 53), lambda v: fields.text(v, "customer", 7), (6, 69)),
            ("reference", (6, 69), lambda v: fields.text(v, "reference", 10), (7, 69)),
            ("order", (7, 69), lambda v: fields.text(v, "order", 10), (10, 7))):
        t.at(*at, f"the {name} field")
        header[name] = bracketed(t.row(at[0]), at[1]).strip()
        keys = (typed(given[name]) if name in given else "") + CR
        if name == "customer":
            if settled_outcome(t, keys, {"next": lambda s: s.cursor != at, "again": lambda s: s.cursor == at},
                               "the field after customer", quiet=("again",)) == "again":
                raise Stuck("CUSTOMER_NOT_FOUND", "")    # sl920 asks for the customer again, without a word
            continue
        t.send(keys)
        t.wait(lambda s: s.cursor != at, f"the field after {name}")
    header["date"] = iso_from_uk(header["date"])
    return header


def get(t: Terminal, given: dict) -> dict:
    """The invoice's header as sl920 shows it; refused for a posted invoice (SL195) or none (SL194). sl920 shows a
    line's description, price and amounts only once the operator is past its quantity, which never happens for an
    unchanged stock line (see amend), so the lines are not read here."""
    _find(t, given.get("invoice"))
    header = _header(t, {})
    t.at(10, 7, "the type field")
    header["type"] = TYPES.get(int(bracketed(t.row(10), 7) or 0))
    t.send("0" + CR)                                  # type 0 ends the amendment unchanged
    _back_at_menu(t)
    return {"invoice": int(given["invoice"])} | header


def amend(t: Terminal, given: dict) -> dict:
    """Walk the invoice in sl920, typing what is given. Every existing line must be passed: with the stock link
    on, a line whose item is not re-keyed brings sl920 into a loop on its quantity (it compares the quantity with
    a stock record it never read), so a line given without "item" refuses with AMEND_QUANTITY_LOOP. Lines beyond
    the invoice's are added."""
    lines = given.get("lines", [])
    _find(t, given.get("invoice"))
    try:
        return _amend(t, given, lines)
    except Stuck:
        raise
    except Refused:
        t.send(ESC)                                   # Esc at a product field: back to the invoice number
        t.at(7, 51, "the invoice number")
        t.send("0" * 8 + CR)
        _back_at_menu(t)
        raise


def _amend(t: Terminal, given: dict, lines: list[dict]) -> dict:
    header = _header(t, given)
    t.at(10, 7, "the type field")
    t.send(CR)
    t.at(FIRST_LINE, PRODUCT, "the first invoice line")
    shown_lines = [_type_line(t, line, n, existing={}) for n, line in enumerate(lines, 1)]
    if settled_outcome(t, " " * 13 + CR, {
            "totals": lambda s: s.cursor in TOTAL_FIELDS or s.cursor == (19, 75),
            "further": lambda s: s.cursor == (16, 61)}, "the totals") == "further":
        t.send("N" + CR)                             # no lines: sl920 ends without storing
        _back_at_menu(t)
        raise Refused("NO_LINES", "")
    totals = _totals(t, given, (19, 75))
    said = _store(t, (19, 75), (16, 61))
    t.send("N" + CR)
    _back_at_menu(t)
    if said:
        raise refusal(said, "INVOICE_NOT_STORED")
    return {"invoice": int(given["invoice"])} | header | {"lines": shown_lines} | totals
