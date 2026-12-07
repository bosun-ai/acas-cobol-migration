"""Reading values off ACAS screens: amounts as shown, bracketed fields, the invoice line and totals rows, the Sales
Ledger enquiry. Pure text."""
from __future__ import annotations

import re

# The invoice line's fields: the column each starts at (sl910 and sl920 alike).
PRODUCT, DESCRIPTION, QUANTITY, PRICE, DISCOUNT, VAT = 2, 17, 53, 60, 72, 79

def amount(text: str) -> str | None:
    """An edited or zero-filled amount ('1,234.50-', '0000016.60') as a plain decimal string; None when blank."""
    t = text.strip().replace(",", "")
    if not t:
        return None
    negative = t.endswith("-") or t.startswith("-")
    digits = t.strip("-").lstrip("0")
    digits = "0" + digits if digits.startswith(".") or not digits else digits
    return ("-" if negative and digits.strip("0.") else "") + digits


def header_value(line: str, label: str) -> str | None:
    m = re.search(re.escape(label) + r"\s*([^*]*)\*", line)
    return m.group(1).strip() or None if m else None


def bracketed(row: str, col: int) -> str:
    """The contents of the [field] whose first character is at column col (1-based)."""
    rest = row.ljust(80)[col - 1:]
    return rest[:rest.index("]")] if "]" in rest else rest


def braces(row: str) -> list[str]:
    """The values shown in {..} and [..] boxes of a totals row, in order."""
    return [v.strip() for v in re.findall(r"[{\[]([^}\]]*)[}\]]", row)]


def parse_line(row: str) -> dict:
    """An invoice line as the entry screen shows it."""
    qty = bracketed(row, QUANTITY).strip()
    vat = bracketed(row, VAT).strip()
    return {"item": bracketed(row, PRODUCT).strip(), "description": bracketed(row, DESCRIPTION).strip(),
            "quantity": int(qty) if qty.isdigit() else qty, "unitPrice": amount(bracketed(row, PRICE)),
            "discount": bracketed(row, DISCOUNT).strip() or None, "vat": int(vat) if vat.isdigit() else vat}


def parse_totals(rows: dict[int, str]) -> dict:
    """The totals screen (rows 14 to 19) as the operator last saw it before the confirmation."""
    sub = braces(rows.get(14, ""))
    carriage = braces(rows.get(16, ""))
    late = braces(rows.get(17, ""))
    total = braces(rows.get(19, ""))
    money = lambda values, i: amount(values[i]) if len(values) > i else None  # noqa: E731
    day = lambda values, i: int(values[i]) if len(values) > i and values[i].isdigit() else None  # noqa: E731
    return {
        "net": money(sub, 0), "vat": money(sub, 1), "gross": money(sub, 2), "days": day(sub, 3),
        "carriage": money(carriage, 0), "carriageVat": money(carriage, 1),
        "lateCharge": money(late, 0), "lateChargeDays": day(late, 2),
        "totalNet": money(total, 0), "totalVat": money(total, 1), "total": money(total, 2),
    }


ITEM = re.compile(r"^\s*(?P<number>\d+)\s+(?P<date>\d\d/\d\d/\d{4})\s(?P<description>.*?)\s+"
                  r"(?P<invoiced>-?[\d,]*\.\d\d-?)\s+(?P<paid>-?[\d,]*\.\d\d-?)\s+(?P<balance>-?[\d,]*\.\d\d-?)\s*$")


def parse_open_items(rows: list[str]) -> list[dict]:
    items = []
    for row in rows:
        m = ITEM.match(row)
        if m:
            items.append({"number": int(m["number"]), "date": f"{m['date'][6:]}-{m['date'][3:5]}-{m['date'][:2]}",
                          "description": m["description"].strip(), "invoiced": amount(m["invoiced"]),
                          "paid": amount(m["paid"]), "balance": amount(m["balance"])})
    return items


def parse_ageing(row: str) -> dict:
    parts = row.split()
    names = ["openItems", "outstanding", "current", "days30", "days60", "days90"]
    if len(parts) != 6:
        return {}
    return {"openItems": int(parts[0])} | {n: amount(p) for n, p in zip(names[1:], parts[1:])}
