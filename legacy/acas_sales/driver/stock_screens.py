"""The Stock Control operations of the sales case, screen first: whatever a screen field can physically take is typed
into it and ACAS answers. A fork of the stock case's item, movement and report operations (bench/acas_stock/driver:
items.py, movements.py, reports.py), which stay as they are for round 1: there the driver checked inputs before the
screens (a zero quantity, a missing unit cost, a quantity of 999,999, a blank stock number) and named the refusal
after the stock contract; here the only checks before the screens are those of fields.py (text that does not fit
its field or is not printable, numbers that do not fit their digits, dates not written YYYY-MM-DD), and a refusal
is what ACAS showed (refusal(): its first message's code, the messages verbatim).

The navigation, field positions and the reading of results (the exporter, the print spool) are the stock case's
(acas.py). On top of it:
- starting `stock` over a broken system file is refused as `sales` is (start_refused: SYSTEM_FILE_IN_USE / ST004,
  SYSTEM_SET_UP), and the business date is read from system.dat itself (sales.business_day), not through the
  exporter, so a case may fault the stock file before its first step;
- an error ACAS shows and waits on (a message on line 23 or 24 and "Hit return" / "Press Return", or a message the
  field is asked again after) ends the operation as a refusal: Return is pressed, and when the screen offers no
  way back the operator closes the terminal (nothing more is written, the system record included).
"""
from __future__ import annotations

import re
from datetime import date
from decimal import Decimal

import acas
import fields
from acas import CR, TAB, Stock, audit, find_item, get_item, items, lookup
from messages import Refused, refusal
from sales import Case, Terminal, business_day, message_lines, start_refused

ESC = "\x1b"
ERROR_ROWS = (23, 24)
ACK = re.compile(r"(?i)hit return|press return|return to continue|return for menu|note .* hit return")


class Stuck(Refused):
    """A refusal after which the operator closes the terminal (no way back to the menu the driver knows)."""


# ------------------------------------------------------------------------------------------------
# A stock session that starts like the sales menu does
# ------------------------------------------------------------------------------------------------
class StockRun(Stock):
    """One `stock` run: the date typed at Start of Day (the business date, or the one being set), the menu, X."""

    def __init__(self, typed_day: str | None = None):
        today = business_day()
        self.typed_day = typed_day or (today.strftime("%d/%m/%Y") if today else " " * 10)
        super().__init__("2000-01-01")           # Stock wants a day; this run types its own
        self.t: Terminal = self.s

    def __enter__(self):
        refused = start_refused(self.t, "Start Of Day", "SYSTEM_FILE_IN_USE")
        if refused:
            raise refused
        t = self.t
        t.at(8, 47, "the date field")
        outcome, said = self.expect(self.typed_day + CR, {"menu": lambda x: x.shows("Stock Control System Menu")
                                                          and x.cursor == (6, 44)}, "the system menu", again=(8, 47))
        if outcome == "again":
            t.close()                            # asked again for the date: the operator gives up
            raise Stuck(*_coded(said, "INVALID_DATE"))
        return self

    def __exit__(self, kind, exc, tb):
        if kind is not None:
            self.t.close()                     # a refusal or failure: the operator closes the terminal
            return False
        return super().__exit__(kind, exc, tb)

    # -- reading ACAS's answer -----------------------------------------------------------------
    def waiting_on_error(self, x) -> bool:
        """The program shows a message and waits for the operator to acknowledge it."""
        return x.cursor[0] in ERROR_ROWS and any(ACK.search(x.row(r)) for r in ERROR_ROWS)

    CAUTIONS = ("ST208",)                     # a caution that waits for Return and goes on

    def expect(self, keys: str, outcomes: dict, what: str, again=None):
        """Send keys and wait for the first named outcome, or for ACAS to refuse: a message it waits on (Return
        is pressed, the terminal closed) or, with `again`, the same field asked again with a message on line 23
        (returned as ("again", messages))."""
        t = self.t
        mark, shown = t.received, len(t.shown)
        t.send(keys)

        def state(x):
            if x.received == mark:
                return None
            for name, holds in outcomes.items():
                if holds(x):
                    return name
            if self.waiting_on_error(x):
                return "error"
            if again is not None and x.cursor == again and t.since(shown):
                return "again"
            return None
        outcome = t.wait(state, what)
        while outcome == "error" and any(m.startswith(self.CAUTIONS) for m in t.since(shown)) and all(
                m.startswith(self.CAUTIONS + ("S-0",)) for m in t.since(shown)):
            mark = t.received
            t.send(CR)                             # acknowledged; the program goes on
            outcome = t.wait(state, what)
        if outcome == "error":
            said = t.since(shown) or message_lines(t, *ERROR_ROWS)
            t.send(CR)
            raise Stuck(*_coded(said, "STOCK_ERROR"))
        if outcome == "again":
            return "again", t.since(shown)
        return outcome, t.since(shown)


def _coded(messages: list[str], fallback: str) -> tuple[str, str]:
    r = refusal(list(dict.fromkeys(messages)), fallback)
    return r.code, r.message


def _refuse(messages: list[str], fallback: str) -> Refused:
    return Refused(*_coded(messages, fallback))


def _unknown(body: dict, allowed: set[str]):
    unknown = set(body) - allowed
    if unknown:
        raise ValueError(f"unknown field {sorted(unknown)[0]}")


# ------------------------------------------------------------------------------------------------
# Items: st010 (menu B)
# ------------------------------------------------------------------------------------------------
FUNCTION_MENU, ITEM_KEY, BLOCK = (7, 43), (4, 21), (5, 7)
RETAIL, COST, VALUE, ITEM_ESCAPE = (13, 17), (13, 57), (14, 17), (19, 76)
BLOCK_FIELDS = [
    ((5, 7), 32, "description"), ((5, 57), 10, "location"),
    ((6, 16), 7, "supplier1"), ((6, 32), 7, "supplier2"), ((6, 57), 7, "supplier3"),
    ((7, 21), 6, "quantityHeld"), ((7, 61), 6, "onOrder"),
    ((8, 21), 6, "reorderPoint"), ((8, 61), 6, "backOrdered"),
    ((9, 21), 6, "reorderQuantity"), ((9, 61), 6, "salesOrdersOutstanding"),
    ((10, 21), 2, "salesAnalysisCode"), ((10, 57), 2, "purchaseAnalysisCode"),
    ((11, 21), 1, "servicesOnly"), ((12, 17), 10, "dateOrdered"), ((12, 57), 10, "dateDue"),
]
COUNTS = {"quantityHeld", "onOrder", "reorderPoint", "backOrdered", "reorderQuantity", "salesOrdersOutstanding"}
EDITABLE = {name for _, _, name in BLOCK_FIELDS} | {"retailPrice", "averageCost", "stockValue"}
DEFAULTS = {"servicesOnly": False, "retailPrice": "0.00", "averageCost": "0.0000", "stockValue": "0.00"}


def _typed_block(values: dict) -> dict[str, str]:
    """Each field of the item block as typed: text padded to its width, counts zero-filled, Y/N, dates dd/mm/yyyy,
    money in full width. Only what a field cannot take is refused here."""
    typed = {}
    for _, width, name in BLOCK_FIELDS:
        value = values.get(name)
        if name in COUNTS:
            typed[name] = fields.digits(value or 0, name, width)
        elif name == "servicesOnly":
            if not isinstance(value, bool):
                raise ValueError("servicesOnly takes true or false")
            typed[name] = "Y" if value else "N"
        elif name in ("dateOrdered", "dateDue"):
            typed[name] = fields.uk_date(value, name) if value else " " * 10
        else:
            typed[name] = fields.text(value or "", name, width)
    typed["retailPrice"] = _money(values.get("retailPrice") or "0", "retailPrice", 7, 2)
    typed["averageCost"] = _money(values.get("averageCost") or "0", "averageCost", 7, 4)
    typed["stockValue"] = _money(values.get("stockValue") or "0", "stockValue", 9, 2)
    return typed


def _money(value, name: str, whole: int, places: int) -> str:
    m = re.fullmatch(r"(\d{1,%d})(?:\.(\d{1,%d}))?" % (whole, places), value if isinstance(value, str) else "")
    if not m:
        raise ValueError(f'{name} takes an amount such as "12.50" ({whole} digits, {places} places)')
    return m.group(1).rjust(whole, "0") + "." + (m.group(2) or "").ljust(places, "0")


def _fill_block(st: StockRun, typed: dict[str, str]):
    """Type the item block and the money fields up to the escape code; ACAS's refusal of the block (a supplier or
    analysis code not on file, a date, ...) is raised after leaving the block with Esc."""
    t = st.t
    for pos, _, name in BLOCK_FIELDS[:-1]:
        t.field(*pos, typed[name], TAB, what=f"item field {name}")
    t.at(*BLOCK_FIELDS[-1][0], "item field dateDue")
    for keys, nxt, what in ((typed["dateDue"] + CR, RETAIL, "the retail price"),
                            (typed["retailPrice"] + CR, COST, "the average cost"),
                            (typed["averageCost"] + CR, VALUE, "the stock value"),
                            (typed["stockValue"] + CR, ITEM_ESCAPE, "the escape code")):
        outcome, said = st.expect(keys, {"next": lambda x, n=nxt: x.cursor == n,
                                         "block": lambda x: x.cursor == BLOCK and bool(x.row(23).strip())},
                                  what, again=BLOCK)
        if outcome in ("block", "again"):
            said = said or [t.row(23).strip()]
            t.send(ESC)
            raise _refuse(said, "ITEM_REFUSED")


def _open_items(st: StockRun, function: str):
    t = st.t
    t.send("B")
    _menu_or_error(st, FUNCTION_MENU, "the st010 function menu")
    t.send(function)
    _menu_or_error(st, ITEM_KEY, "the stock number field")


def _leave_items(st: StockRun):
    t = st.t
    t.wait(lambda x: x.cursor in (ITEM_KEY, FUNCTION_MENU), "the stock number field")
    if t.cursor == ITEM_KEY:
        t.send(" " * 13 + CR)
        t.at(*FUNCTION_MENU, "the st010 function menu")
    t.send("9")


def _ended(x) -> bool:
    """A blank stock number ends an st010 function: back at its function menu."""
    return x.cursor == FUNCTION_MENU


def _number(value, name: str = "stockNumber") -> str:
    return fields.text(value or "", name, 13)


def create_item(body: dict) -> dict:
    _unknown(body, EDITABLE | {"stockNumber", "abbrev"})
    number, abbrev = _number(body.get("stockNumber")), fields.text(body.get("abbrev") or "", "abbrev", 7)
    typed = _typed_block(DEFAULTS | {k: v for k, v in body.items() if k in EDITABLE})
    refused = None
    with StockRun() as st:
        t = st.t
        _open_items(st, "1")
        outcome, said = st.expect(number + CR, {"abbrev": lambda x: x.cursor == (4, 57),
                                                "block": lambda x: x.cursor == BLOCK, "ended": _ended},
                                  "the abbreviated number", again=ITEM_KEY)
        if outcome == "ended":
            refused = Refused("NO_ITEM", "")
        elif outcome == "again":
            refused = _refuse(said, "ITEM_REFUSED")
        else:
            if outcome == "abbrev":
                outcome, said = st.expect(abbrev + CR, {"block": lambda x: x.cursor == BLOCK,
                                                        "asked": lambda x: x.cursor == (4, 57) and bool(
                                                            x.row(23).strip())},
                                          "the item block", again=ITEM_KEY)
            if outcome == "asked":               # ST102: the abbreviated number is asked again; Esc goes back
                refused = _refuse(said or [t.row(23).strip()], "ITEM_REFUSED")
                t.send(ESC)
            elif outcome == "again":
                refused = _refuse(said, "ITEM_REFUSED")
            else:
                try:
                    _fill_block(st, typed)
                    t.send(CR)                   # escape code S: save
                except Refused as error:
                    refused = error
        _leave_items(st)
    if refused:
        raise refused
    return get_item(number.strip().upper())


def amend_item(body: dict) -> dict:
    _unknown(body, EDITABLE | {"stockNumber"})
    number = _number(body.get("stockNumber"))
    current = find_item(number.strip().upper()) or {}
    typed = _typed_block(DEFAULTS | {k: current.get(k) for k in EDITABLE if k in current}
                         | {k: v for k, v in body.items() if k in EDITABLE})
    refused = None
    with StockRun() as st:
        t = st.t
        _open_items(st, "2")
        outcome, said = st.expect(number + CR, {"block": lambda x: x.cursor == BLOCK, "ended": _ended},
                                  "the item block", again=ITEM_KEY)
        if outcome == "ended":
            refused = Refused("NO_ITEM", "")
        elif outcome == "again":
            refused = _refuse(said, "ITEM_NOT_FOUND")
        else:
            try:
                _fill_block(st, typed)
                t.send(CR)
            except Refused as error:
                refused = error
        _leave_items(st)
    if refused:
        raise refused
    return get_item(current["stockNumber"])


def delete_item(body: dict) -> dict:
    _unknown(body, {"stockNumber"})
    number = _number(body.get("stockNumber"))
    refused = None
    with StockRun() as st:
        t = st.t
        _open_items(st, "3")
        outcome, said = st.expect(number + CR, {"escape": lambda x: x.cursor == ITEM_ESCAPE, "ended": _ended},
                                  "the delete action", again=ITEM_KEY)
        if outcome == "ended":
            refused = Refused("NO_ITEM", "")
        elif outcome == "again":
            refused = _refuse(said, "ITEM_REFUSED")
        else:
            t.send(CR)                           # escape code D: delete
            t.at(22, 44, "the delete confirmation")
            outcome, said = st.expect("Y" + CR, {"next": lambda x: x.cursor == ITEM_KEY}, "the deletion")
            if said:
                refused = _refuse(said, "ITEM_REFUSED")
        _leave_items(st)
    if refused:
        raise refused
    return None


def renumber_item(body: dict) -> dict:
    _unknown(body, {"stockNumber", "newStockNumber", "newAbbrev"})
    number = _number(body.get("stockNumber"))
    new_number = _number(body.get("newStockNumber"), "newStockNumber")
    new_abbrev = fields.text(body.get("newAbbrev") or "", "newAbbrev", 7)
    refused = None
    with StockRun() as st:
        t = st.t
        _open_items(st, "4")
        outcome, said = st.expect(number + CR, {"new": lambda x: x.cursor == (16, 21), "ended": _ended},
                                  "the new stock number", again=ITEM_KEY)
        if outcome == "ended":
            refused = Refused("NO_ITEM", "")
        elif outcome == "again":
            refused = _refuse(said, "ITEM_REFUSED")
        else:
            t.send(new_number + CR)
            t.at(16, 57, "the new abbreviated number")
            outcome, said = st.expect(new_abbrev + CR, {"escape": lambda x: x.cursor == ITEM_ESCAPE,
                                                        "asked": lambda x: x.cursor in ((16, 57), (16, 21)) and bool(
                                                            x.row(23).strip())}, "the renumber action")
            if outcome == "asked":                # ST102: asked again for the new abbreviated number
                raise Stuck(*_coded(said or [t.row(23).strip()], "ITEM_REFUSED"))
            t.send(CR)                           # escape code R: renumber
            t.at(22, 47, "the renumber confirmation")
            outcome, said = st.expect("Y" + CR, {"done": lambda x: x.cursor == ITEM_KEY}, "the renumbered record",
                                      again=(16, 21))
            if outcome == "again":
                refused = _refuse(said, "ITEM_REFUSED")
                t.send(" " * 13 + CR)
        _leave_items(st)
    if refused:
        raise refused
    return get_item(new_number.strip().upper())


# ------------------------------------------------------------------------------------------------
# Movements: st020 (menu C)
# ------------------------------------------------------------------------------------------------
MOVEMENTS_MENU, MOVE_KEY, QTY, PRICE, NEXT_LINE = (4, 43), (5, 2), (5, 39), (5, 48), (6, 2)


def _menu_or_error(st: StockRun, where: tuple[int, int], what: str):
    """Wait for a menu (or field) of the program, or for the error it stops on before it (a file it cannot open:
    the message, Return, and the operator closes the terminal)."""
    t = st.t
    mark = len(t.shown)
    t.wait(lambda x: x.cursor == where or st.waiting_on_error(x), what)
    if t.cursor != where:
        said = t.since(mark) or message_lines(t, *ERROR_ROWS)
        t.send(CR)
        raise Stuck(*_coded(said, "STOCK_ERROR"))


def _open_movements(st: StockRun, function: str):
    t = st.t
    t.send("C")
    _menu_or_error(st, MOVEMENTS_MENU, "the stock movements menu")
    t.send(function)
    t.wait(lambda x: x.cursor == MOVE_KEY or st.waiting_on_error(x), "the first entry line")
    if st.waiting_on_error(t):
        said = t.shown[-3:] or message_lines(t, *ERROR_ROWS)
        t.send(CR)
        raise Stuck(*_coded(said, "STOCK_ERROR"))


def _leave_movements(st: StockRun):
    t = st.t
    t.wait(lambda x: x.cursor[1] == 2 and 5 <= x.cursor[0] <= 22 or x.cursor == MOVEMENTS_MENU,
           "a stock number field")
    if t.cursor != MOVEMENTS_MENU:
        t.send(" " * 13 + CR)
        t.at(*MOVEMENTS_MENU, "the stock movements menu")
    t.send("9")


def _typed_quantity(q) -> str:
    """Six digits and the sign character (space, or - for a reversal)."""
    if isinstance(q, bool) or not isinstance(q, int) or not -999999 <= q <= 999999:
        raise ValueError("quantity takes a whole number of at most six digits")
    return f"{abs(q):06d}" + ("-" if q < 0 else " ")


def _movement(body: dict, function: str) -> dict:
    _unknown(body, {"item", "quantity"} | ({"unitCost"} if function == "1" else set()))
    ref = fields.text(body.get("item") or "", "item", 13)
    quantity = _typed_quantity(body.get("quantity", 0))
    cost = _money(body.get("unitCost") or "0", "unitCost", 6, 2) if function == "1" else None
    refused = None
    with StockRun() as st:
        t = st.t
        _open_movements(st, function)
        outcome, said = st.expect(ref + CR, {"quantity": lambda x: x.cursor == QTY,
                                             "menu": lambda x: x.cursor == MOVEMENTS_MENU}, "the quantity",
                                  again=MOVE_KEY)
        if outcome == "menu":                     # a blank stock number ends the entry
            refused = Refused("NO_ITEM", "")
        elif outcome == "again":
            refused = _refuse(said, "ITEM_NOT_FOUND")
        else:
            nxt = PRICE if function == "1" else NEXT_LINE
            outcome, said = st.expect(quantity + CR, {"next": lambda x: x.cursor == nxt,
                                                      "key": lambda x: x.cursor == MOVE_KEY},
                                      "the field after the quantity", again=QTY)
            if outcome == "again":
                refused = _refuse(said, "QUANTITY_REFUSED")
                t.send(ESC)                      # abandon the line
            elif outcome == "key":                # a zero quantity: back to the stock number, without a word
                refused = _refuse(said, "ZERO_QUANTITY")
            elif function == "1":
                outcome, said = st.expect(cost + CR, {"next": lambda x: x.cursor == NEXT_LINE,
                                                      "quantity": lambda x: x.cursor == QTY}, "the next line",
                                          again=PRICE)
                if outcome == "quantity":         # no unit cost: back to the quantity, without a word
                    refused = _refuse(said, "UNIT_COST_REQUIRED")
                    t.send(ESC)
                elif outcome == "again":
                    refused = _refuse(said, "UNIT_COST_REFUSED")
                    t.send(ESC)
        _leave_movements(st)
    if refused:
        raise refused
    entry = audit()["entries"][-1]
    item = get_item(entry["stockNumber"])
    return {"stockNumber": item["stockNumber"], "quantity": entry["quantity"], "unitCost": entry["unitCost"],
            "valueChange": entry["valueChange"], "item": item}


def add_stock(body: dict) -> dict:
    return _movement(body, "1")


def deduct_stock(body: dict) -> dict:
    return _movement(body, "2")


def order(body: dict) -> dict:
    _unknown(body, {"item", "onOrder", "dateOrdered", "dateDue", "backOrdered"})
    ref = fields.text(body.get("item") or "", "item", 13)
    current = lookup(ref.strip()) or {}
    on_order = fields.digits(body.get("onOrder", current.get("onOrder", 0)), "onOrder", 6)
    back = fields.digits(body.get("backOrdered", current.get("backOrdered", 0)), "backOrdered", 6)
    dates = {}
    for name in ("dateOrdered", "dateDue"):
        value = body[name] if name in body else current.get(name)
        dates[name] = fields.uk_date(value, name) if value else " " * 10
    refused = None
    with StockRun() as st:
        t = st.t
        _open_movements(st, "4")
        outcome, said = st.expect(ref + CR, {"quantity": lambda x: x.cursor == QTY}, "the quantity ordered",
                                  again=MOVE_KEY)
        if outcome == "again":
            refused = _refuse(said, "ITEM_NOT_FOUND")
        else:
            for keys, nxt in ((on_order + CR, (5, 47)), (dates["dateOrdered"] + CR, (5, 59)),
                              (dates["dateDue"] + CR, (5, 71)), (back + CR, NEXT_LINE)):
                at = t.cursor
                outcome, said = st.expect(keys, {"next": lambda x, n=nxt: x.cursor == n}, "the next order field",
                                          again=at)
                if outcome == "again":            # asked again with no way out of the line
                    raise Stuck(*_coded(said, "ORDER_REFUSED"))
        _leave_movements(st)
    if refused:
        raise refused
    return get_item(lookup(ref.strip())["stockNumber"])


def period_end(body: dict) -> dict:
    import movements                              # the stock case's report reading
    _unknown(body, {"clearAudit"})
    clear = body.get("clearAudit", False)
    if not isinstance(clear, bool):
        raise ValueError("clearAudit takes true or false")
    batch = audit()["batch"]
    with StockRun() as st:
        t = st.t
        _open_movements_menu(st)
        t.send("5")
        t.wait(lambda x: x.cursor == (4, 35) or st.waiting_on_error(x), "the delete-audit question")
        if st.waiting_on_error(t):
            said = message_lines(t, *ERROR_ROWS)
            t.send(CR)
            raise Stuck(*_coded(t.shown[-2:] or said, "STOCK_ERROR"))
        t.send(("Y" if clear else "N") + CR)
        t.at(*MOVEMENTS_MENU, "the stock movements menu")
        t.send("9")
        jobs = st.spool()
    if len(jobs) != 2:
        raise RuntimeError(f"expected two audit reports, got {len(jobs)} print jobs")
    adds, totals = movements._parse_audit_report(jobs[0], True)
    deds, _ = movements._parse_audit_report(jobs[1], False)
    signed = {}
    for key, entries in (("additions", adds), ("deductions", deds), ("net", adds + deds)):
        total = sum((Decimal(e["valueChange"]) for e in entries), Decimal(0))
        printed = Decimal(totals.get(key, "0"))
        signed[key] = str(-printed if total < 0 else printed)
    return {"batch": batch, "additions": adds, "deductions": deds, "totalAdditions": signed["additions"],
            "totalDeductions": signed["deductions"], "netChange": signed["net"], "auditCleared": clear}


def _open_movements_menu(st: StockRun):
    st.t.send("C")
    _menu_or_error(st, MOVEMENTS_MENU, "the stock movements menu")


# ------------------------------------------------------------------------------------------------
# Reports: st030 (menu D); end of cycle: st040 (menu E); the business date: st000
# ------------------------------------------------------------------------------------------------
REPORTS_MENU, REPLY = (4, 43), (5, 35)
RANGE = {"fromStockNumber": ((8, 25), 13), "toStockNumber": ((9, 25), 13)}
RANGE_ABBREV = {"fromAbbrev": ((11, 25), 7), "toAbbrev": ((12, 25), 7)}


def report(body: dict) -> dict:
    import reports                                # the stock case's report reading
    kind = body.get("report")
    if kind not in reports.MENU_OPTION:
        raise ValueError(f"report takes one of {sorted(reports.MENU_OPTION)}")
    _unknown(body, {"report", "selection", "fromStockNumber", "toStockNumber", "fromAbbrev", "toAbbrev"})
    selection = body.get("selection", "all")
    if kind != "valuation" and selection not in reports.SELECTIONS[kind]:
        raise ValueError(f"selection takes one of {sorted(reports.SELECTIONS[kind])}")
    ranges = {name: fields.text(body.get(name) or "", name, width) for name, (_, width) in (RANGE | RANGE_ABBREV).items()}
    ranged = any(v.strip() for v in ranges.values())
    option = reports.SELECTIONS[kind][selection][1 if ranged else 0] if kind != "valuation" else None
    known_before = {i["stockNumber"] for i in items()}
    refused = None
    with StockRun() as st:
        t = st.t
        t.send("D")
        _menu_or_error(st, REPORTS_MENU, "the reports menu")
        t.send(reports.MENU_OPTION[kind])
        if kind != "valuation":
            t.at(*REPLY, "the report option")
            t.send(option + CR)
        if kind == "valuation" or ranged:
            t.at(*RANGE["fromStockNumber"][0], "the range screen")
            shown = len(t.shown)
            t.send(ranges["fromStockNumber"] + "\t")
            t.at(*RANGE["toStockNumber"][0], "the range 'to' field")
            t.send(ranges["toStockNumber"] + "\t")
            t.wait(lambda x: x.cursor == RANGE_ABBREV["fromAbbrev"][0] or x.cursor == REPORTS_MENU
                   or st.waiting_on_error(x), "the abbreviated range")
            if t.cursor == RANGE_ABBREV["fromAbbrev"][0]:
                t.send(ranges["fromAbbrev"] + "\t")
                t.at(*RANGE_ABBREV["toAbbrev"][0], "the abbreviated 'to' field")
                mark = t.received
                t.send(ranges["toAbbrev"] + CR)
            else:
                mark = -1
            outcome = t.wait(lambda x: None if x.received == mark else
                             "menu" if x.cursor == REPORTS_MENU else
                             "error" if st.waiting_on_error(x) else None,
                             "the report to finish")
            said = t.since(shown)
            if outcome == "error":                # a range refused: Return, then the operator closes the terminal
                t.send(CR)
                raise Stuck(*_coded(said, "REPORT_REFUSED"))
            if said:                              # nothing in the range: back at the menu, nothing printed
                refused = _refuse(said, "REPORT_REFUSED")
        t.at(*REPORTS_MENU, "the reports menu")
        t.send("9")
        jobs = st.spool()
    if refused:
        raise refused
    lines = jobs[-1] if jobs else []
    return reports.PARSERS[kind](lines, known_before)


def end_of_cycle(body: dict) -> dict:
    _unknown(body, {"clearPeriod", "clearYear"})
    period, year = body.get("clearPeriod", False), body.get("clearYear", False)
    for name, value in (("clearPeriod", period), ("clearYear", year)):
        if not isinstance(value, bool):
            raise ValueError(f"{name} takes true or false")
    refused = None
    with StockRun() as st:
        t = st.t
        t.send("E")
        _menu_or_error(st, (4, 44), "the period question")
        t.send(("Y" if period else "N") + CR)
        t.at(6, 59, "the year question")
        shown = len(t.shown)
        mark = t.received
        t.send(("Y" if year else "N") + CR)
        if period or year:
            outcome = t.wait(lambda x: None if x.received == mark else "confirm" if x.cursor == (12, 65) else
                             "refused" if "Press Return" in x.row(24) else None, "the end of cycle confirmation")
            if outcome == "refused":
                refused = _refuse([t.row(23).strip()] + t.since(shown), "AUDIT_REPORTS_NOT_RUN")
                t.send(CR)
            else:
                t.send("Y" + CR)
    if refused:
        raise refused
    return {"clearedPeriod": period, "clearedYear": year}


def set_business_date(body: dict) -> dict:
    _unknown(body, {"date"})
    with StockRun(typed_day=fields.uk_date(body.get("date"), "date")):
        pass                                     # Start of Day records the date; X writes it
    return {"date": body["date"]}


acas.business_date = lambda: (business_day() or date(2000, 1, 1)).isoformat()   # not through the exporter

ACTIONS = {
    "item": lambda i: get_item(str(i["stockNumber"]).upper()),
    "items": lambda i: {"items": items()},
    "create_item": create_item,
    "amend_item": amend_item,
    "delete_item": delete_item,
    "renumber_item": renumber_item,
    "add_stock": add_stock,
    "deduct_stock": deduct_stock,
    "order": order,
    "audit": lambda i: audit(),
    "period_end": period_end,
    "report": report,
    "end_of_cycle": end_of_cycle,
    "business_date": lambda i: {"date": acas.business_date()},
    "set_business_date": set_business_date,
}
