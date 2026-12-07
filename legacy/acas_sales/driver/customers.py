"""Customers: sl010 (menu B: set up, amend, delete, display) and the Sales Ledger enquiry sl020 (menu C).

A customer number is 7 characters: 6 chosen by the operator and a check digit sl010 computes when the customer is
set up (maps09: a weighted sum of the 6 characters' positions in its table, modulo 11). Everywhere else the full 7
are typed; sl010 and sl020 look the number up as typed and never verify the digit.
"""
from __future__ import annotations

import re

import fields
from sales import (CR, ESC, PRESS_RETURN, Refused, Terminal, choose, message_lines, press_return_until, refusal,
                   settled_outcome)
from screens import amount, header_value, parse_ageing, parse_open_items

TAB = "\t"
FUNCTION_MENU = (7, 43)
KEY = (4, 17)
FIRST_FIELD = (6, 17)
ESCAPE = (20, 71)


class Field:
    """One field of the customer form (sl010 display-02): what it is called, where, how wide, what it holds."""

    def __init__(self, name: str, at: tuple[int, int], width: int, kind: str = "text"):
        self.name, self.at, self.width, self.kind = name, at, width, kind

    def shown(self, t: Terminal) -> str:
        row, col = self.at
        return t.row(row).ljust(80)[col - 1:col - 1 + self.width]

    def value(self, t: Terminal):
        text = self.shown(t)
        if self.kind == "number":
            return int(text) if text.strip().isdigit() else text.strip()
        if self.kind == "rate":
            return text.strip()
        return text.rstrip()

    def typed(self, value) -> str:
        """The keys that fill the field with `value`."""
        if self.kind == "number":
            return fields.digits(value, self.name, self.width)
        if self.kind == "rate":
            return fields.rate(value, self.name)
        return fields.text(value, self.name, self.width)


FORM = [
    Field("name", (6, 17), 30), Field("address1", (7, 17), 48), Field("address2", (8, 17), 48),
    Field("deliveryName", (9, 17), 30), Field("deliveryAddress1", (10, 17), 48),
    Field("deliveryAddress2", (11, 17), 48), Field("notes1", (12, 17), 48), Field("notes2", (13, 17), 48),
    Field("phone", (14, 17), 13), Field("extension", (14, 38), 4), Field("fax", (14, 52), 13),
    Field("email", (15, 17), 30),
    Field("lateCharges", (16, 17), 1), Field("minimumBalance", (16, 64), 4, "number"),
    Field("lateLetters", (17, 17), 1), Field("maximumLateCharge", (17, 64), 4, "number"),
    Field("creditPeriod", (18, 17), 2, "number"), Field("emailInvoices", (18, 37), 1),
    Field("emailStatements", (18, 47), 1), Field("emailLetters", (18, 57), 1),
    Field("creditLimit", (19, 17), 7, "number"), Field("discount", (19, 38), 5, "rate"),
]
FIELDS = {f.name: f for f in FORM}
# Values that let a refused form be left: every Y/N field N, an address of two lines
# (sl010 wants 1 to 4 backslash line breaks and a first line of at most 30 characters), no delivery address.
SAFE = {"address1": "A\\B", "address2": "", "deliveryName": "", "deliveryAddress1": "", "deliveryAddress2": "",
        "lateCharges": "N", "lateLetters": "N", "emailInvoices": "N", "emailStatements": "N", "emailLetters": "N"}


def _form_keys(given: dict) -> str:
    """Tab through the form, typing the given fields (in full width) and passing over the others; Return ends it."""
    unknown = set(given) - set(FIELDS)
    if unknown:
        raise ValueError(f"unknown customer field {sorted(unknown)[0]}")
    keys = [FIELDS[f.name].typed(given[f.name]) if f.name in given else "" for f in FORM]
    return TAB.join(keys) + CR


def _code(given: dict, width: int) -> str:
    return fields.text(given.get("code"), "code", width).rstrip()


def _read_form(t: Terminal) -> dict:
    record = {f.name: f.value(t) for f in FORM}
    money = lambda row: t.row(row).ljust(80)[16:28].strip() or None  # noqa: E731
    day = lambda row: t.row(row).ljust(80)[16:26].strip() or None    # noqa: E731
    record.update(unappliedBalance=money(20), currentBalance=money(21), lastInvoice=day(22), lastPayment=day(23))
    return record


# ------------------------------------------------------------------------------------------------
# Inside sl010
# ------------------------------------------------------------------------------------------------
def _open(t: Terminal, function: str):
    choose(t, "B", lambda s: s.cursor == FUNCTION_MENU and s.shows("Function  Menu"), "the customer function menu")
    t.send(function)
    t.at(*KEY, "the customer number field")


def _back_to_menu(t: Terminal):
    """From the customer number field (or the function menu) to the Sales Ledger menu."""
    if t.cursor == KEY:
        t.send(CR)                                     # a blank number ends the function
    t.at(*FUNCTION_MENU, "the customer function menu")
    t.send("9")


def _look_up(t: Terminal, code: str, found_at: tuple[int, int]):
    """Type a customer number at sl010's key field; refuses (and leaves) when it is not on file."""
    mark = len(t.shown)
    outcome = settled_outcome(t, code.ljust(7) + CR, {
        "found": lambda s: s.cursor == found_at,
        "not found": lambda s: s.cursor == KEY and s.shows("W-003"),
    }, f"customer {code}")
    if outcome == "not found":
        refused = refusal(t.since(mark) or message_lines(t, 23), "CUSTOMER_NOT_FOUND")
        _back_to_menu(t)
        raise refused


def _submit_form(t: Terminal, given: dict):
    """Fill the form and end it; refuses with what ACAS said when it does not reach the escape code, after
    leaving the form with safe values and Q (nothing is written)."""
    mark = len(t.shown)
    outcome = settled_outcome(t, _form_keys(given), {
        "accepted": lambda s: s.cursor == ESCAPE,
        "press return": lambda s: s.cursor == PRESS_RETURN and s.shows("Press Return"),
        "address error": lambda s: s.cursor == FIRST_FIELD and (s.shows("SL101") or s.shows("Error")),
    }, "the escape code")
    if outcome == "accepted":
        return
    seen = t.since(mark)
    if outcome == "press return":
        press_return_until(t, lambda s: s.cursor == FIRST_FIELD, "the form again")
    seen += [line[line.index("SL101"):].strip() for line in message_lines(t, 7, 10) if "SL101" in line]
    settled_outcome(t, _form_keys(SAFE), {"accepted": lambda s: s.cursor == ESCAPE}, "the escape code")
    t.send("Q" + CR)
    t.wait(lambda s: s.cursor in (KEY, FUNCTION_MENU), "the customer number or function menu")
    _back_to_menu(t)
    raise refusal(list(dict.fromkeys(seen)), "CUSTOMER_FORM_REFUSED")


def get(t: Terminal, given: dict) -> dict:
    """The customer record as sl010 displays it."""
    code = _code(given, 7)
    _open(t, "5")
    _look_up(t, code, ESCAPE)
    record = {"code": t.row(4).ljust(80)[16:23].rstrip()} | _read_form(t)
    t.send("Q" + CR)
    t.at(*FUNCTION_MENU, "the customer function menu")
    t.send("9")
    return record


def create(t: Terminal, given: dict) -> dict:
    code = _code(given, 7)
    changes = {k: v for k, v in given.items() if k != "code"}
    _open(t, "1")
    mark = len(t.shown)
    outcome = settled_outcome(t, code + CR, {
        "form": lambda s: s.cursor == FIRST_FIELD,
        "exists": lambda s: s.cursor == KEY and s.row(6)[16:46].strip() != "",   # its record is shown
        "silent": lambda s: s.cursor == KEY,
    }, f"customer {code}", quiet=("silent",))
    if outcome != "form":
        shown = t.since(mark) or message_lines(t, 23)
        _back_to_menu(t)
        # On file: sl010 shows that customer's record (its W-005 never reaches the screen). Not computable: maps09
        # takes 0-9, A-Z and "-" only (not a space), and sl010 asks for the number again without a word.
        raise refusal(shown, "CUSTOMER_EXISTS") if outcome == "exists" else Refused("CUSTOMER_NUMBER_REJECTED", "")
    digit = re.search(r"Check Digit \{(.)\}", t.row(4))
    created = code[:6] + (digit.group(1) if digit else "")
    _submit_form(t, changes)
    t.send("S" + CR)
    t.at(*KEY, "the next customer number")
    _back_to_menu(t)
    return {"code": created}


def amend(t: Terminal, given: dict) -> dict:
    code = _code(given, 7)
    changes = {k: v for k, v in given.items() if k != "code"}
    _open(t, "2")
    _look_up(t, code, FIRST_FIELD)
    _submit_form(t, changes)
    t.send("S" + CR)
    t.at(*KEY, "the next customer number")
    _back_to_menu(t)
    return {"code": code}


def delete(t: Terminal, given: dict) -> dict:
    """K (kill) deletes the customer, D marks it dormant; both are refused while it has a balance (SL109)."""
    code = _code(given, 7)
    dormant = given.get("dormant", False)
    if not isinstance(dormant, bool):
        raise ValueError("dormant takes true or false")
    _open(t, "3")
    _look_up(t, code, ESCAPE)
    outcome = settled_outcome(t, ("D" if dormant else "K") + CR, {
        "deleted": lambda s: s.cursor == FUNCTION_MENU,
        "active": lambda s: s.cursor == KEY and s.shows("SL109"),
        "dormant": lambda s: s.cursor == KEY,
    }, "the deletion")
    if outcome == "active":
        refused = refusal(message_lines(t, 5), "ACTIVE_ACCOUNT")
        _back_to_menu(t)
        raise refused
    _back_to_menu(t)
    return {"code": code, "deleted": not dormant, "dormant": dormant}


# ------------------------------------------------------------------------------------------------
# sl020: the Sales Ledger enquiry
# ------------------------------------------------------------------------------------------------


def ledger(t: Terminal, given: dict) -> dict:
    """The sl020 enquiry of one customer: balances, open items, ageing. sl020 refuses to start until an invoice
    has ever been entered (the open item file exists)."""
    code = _code(given, 7)
    mark = len(t.shown)
    if choose(t, "C", lambda s: "enquiry" if s.cursor == (3, 51) else "refused" if s.cursor == PRESS_RETURN
              else None, "the Sales Ledger enquiry") == "refused":
        shown = t.since(mark)
        t.send(CR)
        raise refusal(shown, "ENQUIRY_REFUSED")
    outcome = settled_outcome(t, code.ljust(7) + CR, {
        "shown": lambda s: s.shows("Select: 'P'rint"),
        "not found": lambda s: s.cursor == (3, 51),
    }, "the enquiry")
    if outcome == "not found":
        t.send(CR)
        raise Refused("CUSTOMER_NOT_FOUND", "")          # sl020 says nothing and asks again
    ledger = {"balance": amount(header_value(t.row(3), "Balance") or ""),
              "yearToDate": amount(header_value(t.row(4), "Ytd") or ""),
              "unapplied": amount(header_value(t.row(4), "Unapplied") or ""),
              "creditLimit": amount(header_value(t.row(5), "Credit") or ""),
              "unposted": amount(header_value(t.row(5), "Unposted") or "")}
    items = parse_open_items([t.row(r) for r in range(8, 21)])
    while t.shows("'M'ore"):
        settled_outcome(t, "M", {"next": lambda s: s.shows("Select: 'P'rint")}, "the next enquiry page")
        items += [i for i in parse_open_items([t.row(r) for r in range(8, 21)]) if i not in items]
    ledger["openItems"] = items
    ledger["ageing"] = parse_ageing(t.row(22))
    t.send("E")
    t.wait(lambda s: s.shows("Sales Ledger System Menu"), "the Sales Ledger menu")
    return ledger


__all__ = ["ESC", "amend", "create", "delete", "get", "ledger", "parse_ageing", "parse_open_items"]
