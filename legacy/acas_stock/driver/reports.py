"""Reports through st030 (menu D), end of cycle through st040 (menu E), the business date (st000)."""
from __future__ import annotations

import re
from datetime import date

from acas import CR, BusinessError, Stock, invalid, items, text

REPORTS_MENU = (4, 43)
REPLY = (5, 35)
RANGE_FROM, RANGE_TO = (8, 25), (9, 25)

SELECTIONS = {
    # report: {selection: (option without a range, option with a range)}
    "reorder": {"all": ("1", "2"), "understocked": ("3", "4"), "out-of-stock": ("5", "6"), "on-order": ("7", "8")},
    "activity": {"all": ("1", "2"), "current-period": ("3", "5"), "to-date": ("4", "6")},
}
MENU_OPTION = {"valuation": "1", "activity": "2", "reorder": "3"}


def _amount(field: str) -> str:
    t = field.strip().replace(",", "")
    if not t:
        return "0.00"
    return ("-" + t.rstrip("-")) if t.endswith("-") else t


def _number(field: str) -> int:
    t = field.strip().replace(",", "")
    if not t:
        return 0
    return -int(t.rstrip("-")) if t.endswith("-") else int(t)


def _uk_iso(field: str) -> str | None:
    t = field.strip()
    return f"{t[6:10]}-{t[3:5]}-{t[0:2]}" if t else None


def _range(query: dict) -> tuple[str, str]:
    lo = text(query.get("fromStockNumber", ""), "fromStockNumber", 13, upper=True)
    hi = text(query.get("toStockNumber", ""), "toStockNumber", 13, upper=True)
    return lo, hi


def _rows(lines: list[str], known: set[str], start: int, end: int):
    """Report lines that carry an item: their stock-number column holds a stock number on file."""
    for raw in lines:
        line = raw.ljust(132)
        if line[start:end].strip() in known:
            yield line


def run_report(kind: str, query: dict) -> dict:
    lo, hi = _range(query)
    selection = query.get("selection", "all")
    if kind != "valuation" and selection not in SELECTIONS[kind]:
        raise invalid("selection", f"selection must be one of {', '.join(SELECTIONS[kind])}")
    ranged = bool(lo or hi)
    option = SELECTIONS[kind][selection][1 if ranged else 0] if kind != "valuation" else None
    known_before = {i["stockNumber"] for i in items()}
    error = None
    with Stock() as st:
        s = st.s
        s.send("D")
        s.at(*REPORTS_MENU, "the reports menu")
        s.send(MENU_OPTION[kind])
        if kind != "valuation":
            s.at(*REPLY, "the report option")
            s.send(option + CR)
        if kind == "valuation" or ranged:
            s.at(*RANGE_FROM, "the range screen")
            s.send(lo.ljust(13) + "\t")
            s.at(*RANGE_TO, "the range 'to' field")
            mark = s.received
            s.send(hi.ljust(13) + CR)

            def after(x):
                if x.received == mark:
                    return None
                if x.cursor == REPORTS_MENU:
                    return "menu"
                if "Press Return" in x.row(24):
                    return re.search(r"ST\d{3}", x.row(23)).group(0) if re.search(r"ST\d{3}", x.row(23)) else "?"
                return None
            outcome = s.wait(after, "the report to finish")
            if outcome == "ST307":
                error = BusinessError(400, "INVALID_RANGE", "the 'from' stock number is after the 'to' one")
                s.send(CR)
                s.at(*RANGE_FROM, "the range screen")
                s.send(" " * 13 + "\t")             # clear the range and run the report unprinted
                s.at(*RANGE_TO, "the range 'to' field")
                s.send(" " * 13 + CR)
                s.at(*REPORTS_MENU, "the reports menu")
            elif outcome == "ST306":                 # no stock number at or after 'from'
                error = BusinessError(404, "NO_ITEMS_IN_RANGE", "no stock numbers within the range qualify")
                s.send(CR)
            elif outcome != "menu":
                raise RuntimeError(f"unexpected report outcome {outcome}")
        s.at(*REPORTS_MENU, "the reports menu")
        s.send("9")
        jobs = st.spool()
    if error:
        raise error
    if not jobs and ranged:          # ACAS prints nothing and shows ST302
        raise BusinessError(404, "NO_ITEMS_IN_RANGE", "no stock numbers within the range qualify")
    lines = jobs[-1] if jobs else []
    return PARSERS[kind](lines, known_before)


def _valuation(lines, known) -> dict:
    out, total = [], "0.00"
    for line in _rows(lines, known, 9, 24):
        out.append({"abbrev": line[0:9].strip(), "stockNumber": line[9:24].strip(),
                    "description": line[24:57].strip(), "averageCost": _amount(line[57:71]),
                    "lastCost": _amount(line[71:83]), "quantityHeld": _number(line[83:91]),
                    "stockValue": _amount(line[99:113]), "retailPrice": _amount(line[113:125])})
    for raw in lines:
        if "Total Value:" in raw:
            total = _amount(raw.ljust(132)[99:113])
    for item in out:
        if "." in item["averageCost"] and len(item["averageCost"].split(".")[1]) == 2:
            item["averageCost"] += "00"           # ACAS blanks two trailing zero places
    return {"items": out, "totalValue": total}


def _activity(lines, known) -> dict:
    out = []
    for line in _rows(lines, known, 8, 22):
        out.append({"abbrev": line[0:8].strip(), "stockNumber": line[8:22].strip(),
                    "description": line[22:50].strip(), "quantityHeld": _number(line[55:62]),
                    "retailPrice": _amount(line[62:72]), "averageCost": _amount(line[72:82]),
                    "stockValue": _amount(line[82:94]),
                    "periodAdditions": _number(line[94:100]), "periodDeductions": _number(line[100:106]),
                    "periodNet": _number(line[106:113]),
                    "toDateAdditions": _number(line[113:119]), "toDateDeductions": _number(line[119:125]),
                    "toDateNet": _number(line[125:132])})
    return {"items": out}


def _reorder(lines, known) -> dict:
    out = []
    flags = {"U": "understocked", "0": "out-of-stock", " ": None}
    for line in _rows(lines, known, 8, 22):
        out.append({"abbrev": line[0:8].strip(), "stockNumber": line[8:22].strip(), "status": flags[line[22]],
                    "description": line[25:58].strip(), "supplier": line[58:65].strip() or None,
                    "quantityHeld": _number(line[65:71]), "reorderPoint": _number(line[71:77]),
                    "reorderQuantity": _number(line[77:83]), "averageCost": _amount(line[83:92]),
                    "onOrder": _number(line[92:99]), "dateOrdered": _uk_iso(line[99:110]),
                    "dateDue": _uk_iso(line[110:120]), "backOrdered": _number(line[120:126])})
    return {"items": out}


PARSERS = {"valuation": _valuation, "activity": _activity, "reorder": _reorder}


# ------------------------------------------------------------------------------------------
def end_of_cycle(body: dict) -> dict:
    if set(body) - {"clearPeriod", "clearYear"}:
        raise invalid(sorted(set(body) - {"clearPeriod", "clearYear"})[0], "unknown field")
    period, year = body.get("clearPeriod", False), body.get("clearYear", False)
    for name, value in (("clearPeriod", period), ("clearYear", year)):
        if not isinstance(value, bool):
            raise invalid(name, f"{name} must be true or false")
    error = None
    with Stock() as st:
        s = st.s
        s.send("E")
        s.at(4, 44, "the period question")
        s.send(("Y" if period else "N") + CR)
        s.at(6, 59, "the year question")
        mark = s.received
        s.send(("Y" if year else "N") + CR)
        if period or year:
            def state(x):
                if x.received == mark:
                    return None
                if x.cursor == (12, 65):
                    return "confirm"
                if "NOT run audit reports" in x.row(23) and "Press Return" in x.row(24):
                    return "refused"
                return None
            if s.wait(state, "the end of cycle confirmation") == "refused":
                error = BusinessError(409, "AUDIT_REPORTS_NOT_RUN",
                                      "run the period-end audit reports since the last movement first")
                s.send(CR)
            else:
                s.send("Y" + CR)
    if error:
        raise error
    return {"clearedPeriod": period, "clearedYear": year}


def set_business_date(body: dict) -> dict:
    if set(body) - {"date"}:
        raise invalid(sorted(set(body) - {"date"})[0], "unknown field")
    value = body.get("date")
    if not isinstance(value, str) or not re.match(r"^\d{4}-\d{2}-\d{2}$", value):
        raise BusinessError(400, "INVALID_DATE", "date must be YYYY-MM-DD", "date")
    try:
        d = date.fromisoformat(value)
    except ValueError:
        raise BusinessError(400, "INVALID_DATE", "date is not a calendar date", "date") from None
    with Stock(day=d.isoformat()):
        pass                                       # Start of Day records the date; X writes it
    return {"date": d.isoformat()}
