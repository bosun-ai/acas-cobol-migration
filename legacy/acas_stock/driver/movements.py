"""Stock movements through st020 (menu C): additions, deductions, order details, period-end audit."""
from __future__ import annotations

import re
from datetime import date
from decimal import Decimal

from acas import (CR, BusinessError, Stock, amount, audit, invalid, lookup, money, text)

ESC = "\x1b"
MOVEMENTS_MENU = (4, 43)
KEY, QTY, PRICE, NEXT_LINE = (5, 2), (5, 39), (5, 48), (6, 2)
PRESS_RETURN = "Press Return To Continue"

LOOKUP_ERRORS = {
    "ST203": (404, "ITEM_NOT_FOUND", "no item has that abbreviated code"),
    "ST214": (404, "ITEM_NOT_FOUND", "no item has that stock number"),
    "ST217": (409, "SERVICES_ONLY_ITEM", "the item is a services-only product"),
}
QUANTITY_ERRORS = {
    "ST204": (400, "QUANTITY_TOO_LARGE", "the quantity must be below 999,999"),
    "ST205": (409, "STOCK_LIMIT_EXCEEDED", "the stock held cannot exceed 999,999"),
    "ST206": (409, "INSUFFICIENT_STOCK", "the stock held cannot go below zero"),
}


def _error(table, code):
    if code not in table:
        raise RuntimeError(f"unexpected {code} in stock movements")
    return BusinessError(*table[code])


def _reference(body) -> str:
    return text(body.get("item"), "item", 13, required=True, upper=True)


def _quantity(body) -> int:
    q = body.get("quantity")
    if isinstance(q, bool) or not isinstance(q, int) or q == 0:
        raise invalid("quantity", "quantity must be a non-zero whole number")
    if abs(q) > 999998:
        raise BusinessError(400, "QUANTITY_TOO_LARGE", "the quantity must be below 999,999")
    return q


def _typed_quantity(q: int) -> str:
    return f"{abs(q):06d}" + ("-" if q < 0 else " ")


def _open(st: Stock, function: str):
    s = st.s
    s.send("C")
    s.at(*MOVEMENTS_MENU, "the stock movements menu")
    s.send(function)
    s.at(*KEY, "the first entry line")


def _leave(st: Stock):
    """From the stock number field of an entry line back to the system menu."""
    s = st.s
    s.wait(lambda x: x.cursor[1] == 2 and 5 <= x.cursor[0] <= 22, "a stock number field")
    s.send(" " * 13 + CR)
    s.at(*MOVEMENTS_MENU, "the stock movements menu")
    s.send("9")


def _wait_quantity_result(st: Stock, keys: str, next_field):
    """Submit a quantity: returns None when the program moved on to next_field, or the ST code.
    ST208 (stock becomes zero) is a caution that waits for Return; it is acknowledged."""
    s = st.s
    mark = s.received
    s.send(keys)

    def state(x):
        if x.received == mark:
            return None
        if x.cursor == next_field:
            return "ok"
        if PRESS_RETURN in x.row(24) and x.cursor == (24, 79):
            return "press-return"
        m = re.search(r"\b(ST\d{3})\b", x.row(23))
        if m and m.group(1) != "ST208" and x.cursor in (QTY, KEY):
            return m.group(1)
        return None
    result = s.wait(state, f"the field after the quantity ({next_field})")
    if result == "press-return":
        s.send(CR)
        s.at(*next_field, "the field after the quantity")
        return None
    return None if result == "ok" else result


def _movement(body, function: str) -> tuple[str, int, Decimal | None]:
    allowed = {"item", "quantity"} | ({"unitCost"} if function == "1" else set())
    unknown = set(body) - allowed
    if unknown:
        raise invalid(sorted(unknown)[0], f"unknown field {sorted(unknown)[0]}")
    ref, q = _reference(body), _quantity(body)
    cost = None
    if function == "1":
        raw = body.get("unitCost")
        if raw in (None, "0", "0.0", "0.00") or (isinstance(raw, str) and re.match(r"^0*(\.0*)?$", raw)):
            raise BusinessError(400, "UNIT_COST_REQUIRED", "an addition needs a unit cost above zero")
        cost = money(raw, "unitCost", 6, 2)
    error = None
    with Stock() as st:
        s = st.s
        _open(st, function)
        code = st.submit(ref.ljust(13) + CR, lambda x: x.cursor == QTY, "the quantity field", error_at=KEY)
        if code:
            error = _error(LOOKUP_ERRORS, code)
        else:
            nxt = PRICE if function == "1" else NEXT_LINE
            code = _wait_quantity_result(st, _typed_quantity(q) + CR, nxt)
            if code in LOOKUP_ERRORS:                    # deductions check services after the quantity
                error = _error(LOOKUP_ERRORS, code)
            elif code:
                error = _error(QUANTITY_ERRORS, code)
                s.at(*QTY, "the quantity field")
                s.send(ESC)                              # abandon the line
            elif function == "1":
                s.send(amount(cost, 6, 2) + CR)
                s.at(*NEXT_LINE, "the next entry line")
        _leave(st)
    if error:
        raise error
    return ref, q, cost


def _result(ref: str) -> dict:
    from acas import get_item
    entry = audit()["entries"][-1]
    item = get_item(entry["stockNumber"])
    return {"stockNumber": item["stockNumber"], "quantity": entry["quantity"], "unitCost": entry["unitCost"],
            "valueChange": entry["valueChange"], "item": item}


def add(body: dict) -> dict:
    ref, _, _ = _movement(body, "1")
    return _result(ref)


def deduct(body: dict) -> dict:
    ref, _, _ = _movement(body, "2")
    return _result(ref)


# ------------------------------------------------------------------------------------------
# Order details (function 4)
# ------------------------------------------------------------------------------------------
def _order_date(body: dict, field: str, current: str | None) -> str:
    value = body[field] if field in body else current
    if value is None or value == "":
        return " " * 10
    if not isinstance(value, str) or not re.match(r"^\d{4}-\d{2}-\d{2}$", value):
        raise BusinessError(400, "INVALID_DATE", f"{field} must be a date YYYY-MM-DD", field)
    try:
        d = date.fromisoformat(value)
    except ValueError:
        raise BusinessError(400, "INVALID_DATE", f"{field} is not a calendar date", field) from None
    return d.strftime("%d/%m/%Y")


def order(body: dict) -> dict:
    from acas import get_item
    ref = _reference(body)
    unknown = set(body) - {"item", "onOrder", "dateOrdered", "dateDue", "backOrdered"}
    if unknown:
        raise invalid(sorted(unknown)[0], f"unknown field {sorted(unknown)[0]}")
    current = lookup(ref)
    quantities = {}
    for name in ("onOrder", "backOrdered"):
        value = body.get(name, current[name] if current else 0)
        if isinstance(value, bool) or not isinstance(value, int) or value < 0:
            raise invalid(name, f"{name} must be a whole number from 0")
        if value > 999998:
            raise BusinessError(400, "QUANTITY_TOO_LARGE", f"{name} must be below 999,999", name)
        quantities[name] = value
    ordered = _order_date(body, "dateOrdered", current and current["dateOrdered"])
    due = _order_date(body, "dateDue", current and current["dateDue"])
    error = None
    with Stock() as st:
        s = st.s
        _open(st, "4")
        code = st.submit(ref.ljust(13) + CR, lambda x: x.cursor == QTY, "the quantity ordered field", error_at=KEY)
        if code:
            error = _error(LOOKUP_ERRORS, code)
        else:
            s.send(f"{quantities['onOrder']:06d}" + CR)
            s.field(5, 47, ordered)
            s.field(5, 59, due)
            s.field(5, 71, f"{quantities['backOrdered']:06d}")
            s.at(*NEXT_LINE, "the next entry line")
        _leave(st)
    if error:
        raise error
    return get_item(lookup(ref)["stockNumber"])


# ------------------------------------------------------------------------------------------
# End of period audit reports (function 5)
# ------------------------------------------------------------------------------------------
LINE = re.compile(r"^(?P<date>\d\d/\d\d/\d{4}) (?P<rest>.*)$")


def _money(field: str) -> str:
    """An edited amount such as '1,234.50-' as a plain decimal string."""
    t = field.strip().replace(",", "")
    if not t:
        return "0.00"
    sign = "-" if t.endswith("-") else ""
    return sign + t.rstrip("-")


def _parse_audit_report(lines: list[str], additions: bool) -> tuple[list[dict], dict[str, str]]:
    entries, totals = [], {}
    for raw in lines:
        line = raw.ljust(132)
        if LINE.match(line):
            entry = {"date": f"{line[6:10]}-{line[3:5]}-{line[0:2]}",
                     "stockNumber": line[11:25].strip(), "description": line[25:57].strip(),
                     "quantity": int(_money(line[57:65]).split(".")[0]),
                     "valueChange": _money(line[76:89])}
            if additions:
                entry["unitCost"] = _money(line[65:76])
            entries.append(entry)
        for label, key in ((" Total Additions", "additions"), (" Total Deductions", "deductions"),
                           (" Total Changes", "net")):
            if line[55:].startswith(label):
                totals[key] = _money(line[55 + 19:])
    return entries, totals


def period_end(body: dict) -> dict:
    if set(body) - {"clearAudit"}:
        raise invalid(sorted(set(body) - {"clearAudit"})[0], "unknown field")
    clear = body.get("clearAudit", False)
    if not isinstance(clear, bool):
        raise invalid("clearAudit", "clearAudit must be true or false")
    batch = audit()["batch"]
    with Stock() as st:
        s = st.s
        s.send("C")
        s.at(*MOVEMENTS_MENU, "the stock movements menu")
        s.send("5")
        s.at(4, 35, "the delete-audit question")
        s.send(("Y" if clear else "N") + CR)
        s.at(*MOVEMENTS_MENU, "the stock movements menu")
        s.send("9")
        jobs = st.spool()
    if len(jobs) != 2:
        raise RuntimeError(f"expected two audit reports, got {len(jobs)} print jobs")
    adds, totals = _parse_audit_report(jobs[0], True)
    deds, _ = _parse_audit_report(jobs[1], False)
    signed = {}
    for key, entries in (("additions", adds), ("deductions", deds), ("net", adds + deds)):
        # ACAS prints the totals without a sign; the sign is that of the entries' sum.
        total = sum((Decimal(e["valueChange"]) for e in entries), Decimal(0))
        printed = Decimal(totals.get(key, "0"))
        signed[key] = str(-printed if total < 0 else printed)
    return {"batch": batch, "additions": adds, "deductions": deds,
            "totalAdditions": signed["additions"], "totalDeductions": signed["deductions"],
            "netChange": signed["net"], "auditCleared": clear}
