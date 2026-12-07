"""The contract's business operations, performed on the real ACAS stock module.

Changes go through the ACAS screens (stock -> st010/st020/st030/st040), one `stock` session per
operation, started with the business date at Start of Day and left with X so ACAS writes its
system record. State is read back with the case's exporter (stkexport, ACAS's own record
layouts) and printed reports are read from the lpr stand-in's spool directory.
"""
from __future__ import annotations

import csv
import os
import re
import shutil
import subprocess
import tempfile
from datetime import date
from decimal import Decimal

from screen import CR, TAB, Session, program_env  # noqa: F401 (TAB re-exported)

DATA = os.environ.get("ACAS_LEDGERS", "/opt/legacy/data")
WORK = "/tmp/acas-adapter"
SPOOL = WORK + "/spool"
ERROR_ROW = 23


class BusinessError(Exception):
    def __init__(self, status: int, code: str, message: str, field: str | None = None):
        super().__init__(message)
        self.status, self.code, self.message, self.field = status, code, message, field


def invalid(field: str, message: str) -> BusinessError:
    return BusinessError(400, "VALIDATION_ERROR", message, field)


# ------------------------------------------------------------------------------------------
# Reading state: the exporter's tab-separated files
# ------------------------------------------------------------------------------------------
def export() -> dict[str, list[dict[str, str]]]:
    os.makedirs(WORK, exist_ok=True)
    out = tempfile.mkdtemp(dir=WORK)
    try:
        env = dict(program_env(), STKOUT=out, STKSEP="TAB", COB_LS_VALIDATE="false")
        done = subprocess.run(["/opt/legacy/bin/stkexport"], cwd=DATA, env=env, capture_output=True, text=True)
        if done.returncode != 0:
            raise RuntimeError(f"stkexport failed: {done.stderr}")
        tables = {}
        for name in ("system", "items", "history", "suppliers", "audit"):
            with open(f"{out}/{name}.csv", newline="") as f:
                tables[name] = list(csv.DictReader(f, delimiter="\t", quoting=csv.QUOTE_NONE))
        return tables
    finally:
        shutil.rmtree(out, ignore_errors=True)


def system() -> dict[str, str]:
    return {row["key"]: row["value"] for row in export()["system"]}


def _int(text: str) -> int:
    return int(text or 0)


def _item(row: dict[str, str], history: dict[int, tuple[int, int]]) -> dict:
    return {
        "stockNumber": row["stock_number"],
        "abbrev": row["abbrev"],
        "description": row["description"],
        "location": row["location"],
        "supplier1": row["supplier_1"] or None,
        "supplier2": row["supplier_2"] or None,
        "supplier3": row["supplier_3"] or None,
        "salesAnalysisCode": row["sales_code"] or None,
        "purchaseAnalysisCode": row["purchase_code"] or None,
        "servicesOnly": row["services_only"] == "Y",
        "quantityHeld": _int(row["quantity_held"]),
        "reorderPoint": _int(row["reorder_point"]),
        "reorderQuantity": _int(row["reorder_quantity"]),
        "onOrder": _int(row["on_order"]),
        "backOrdered": _int(row["back_ordered"]),
        "salesOrdersOutstanding": _int(row["sales_orders_outstanding"]),
        "retailPrice": row["retail_price"],
        "averageCost": row["average_cost"],
        "lastCost": row["last_cost"],
        "stockValue": row["stock_value"],
        "dateOrdered": row["date_ordered"] or None,
        "dateDue": row["date_due"] or None,
        "periodAdditions": _int(row["period_additions"]),
        "periodDeductions": _int(row["period_deductions"]),
        "history": [{"month": m, "additions": history.get(m, (0, 0))[0],
                     "deductions": history.get(m, (0, 0))[1]} for m in range(1, 13)],
    }


def items() -> list[dict]:
    tables = export()
    history: dict[str, dict[int, tuple[int, int]]] = {}
    for h in tables["history"]:
        history.setdefault(h["stock_number"], {})[int(h["month"])] = (_int(h["additions"]), _int(h["deductions"]))
    return [_item(row, history.get(row["stock_number"], {})) for row in tables["items"]]


def find_item(stock_number: str) -> dict | None:
    return next((i for i in items() if i["stockNumber"] == stock_number), None)


def get_item(stock_number: str) -> dict:
    found = find_item(stock_number)
    if not found:
        raise BusinessError(404, "ITEM_NOT_FOUND", f"stock number {stock_number} not on file")
    return found


def lookup(ref: str) -> dict | None:
    """The movement screens' rule: up to 7 characters is an abbreviated code, longer a stock number."""
    ref = ref.upper()
    key = "abbrev" if len(ref) <= 7 else "stockNumber"
    return next((i for i in items() if i[key] == ref), None)


def audit() -> dict:
    tables = export()
    sysrec = {row["key"]: row["value"] for row in tables["system"]}
    entries = [{
        "type": a["type"], "stockNumber": a["stock_number"], "description": a["description"],
        "date": a["date"] or None, "quantity": _int(a["quantity"]), "unitCost": a["unit_cost"],
        "valueChange": a["value_change"], "reversal": a["reversal"] == "Y",
    } for a in tables["audit"]]
    return {"batch": int(sysrec["audit_batch"]), "entries": entries}


def business_date() -> str:
    return system()["business_date"]


# ------------------------------------------------------------------------------------------
# Field formats: what the screen fields accept
# ------------------------------------------------------------------------------------------
TEXT_OK = re.compile(r"^[\x20-\x7e]*$")


def text(value, field: str, width: int, required: bool = False, upper: bool = False) -> str:
    if value is None:
        value = ""
    if not isinstance(value, str) or not TEXT_OK.match(value) or len(value) > width:
        raise invalid(field, f"{field} must be printable text of at most {width} characters")
    if value.startswith(" "):
        raise invalid(field, f"{field} must not start with a space")
    if required and not value.strip():
        raise invalid(field, f"{field} is required")
    return value.upper() if upper else value


def count(value, field: str, limit: int = 999999) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or value < 0 or value > limit:
        raise invalid(field, f"{field} must be a whole number from 0 to {limit}")
    return value


MONEY = re.compile(r"^\d+(\.\d+)?$")


def money(value, field: str, digits: int, places: int) -> Decimal:
    if not isinstance(value, str) or not MONEY.match(value):
        raise invalid(field, f"{field} must be a decimal string such as \"12.50\"")
    amount = Decimal(value)
    if -amount.as_tuple().exponent > places or amount >= Decimal(10) ** digits:
        raise invalid(field, f"{field} allows {digits} digits and {places} decimal places")
    return amount


def iso_date(value, field: str) -> date | None:
    if value is None or value == "":
        return None
    if not isinstance(value, str) or not re.match(r"^\d{4}-\d{2}-\d{2}$", value):
        raise BusinessError(400, "INVALID_DATE", f"{field} must be a date YYYY-MM-DD", field)
    try:
        return date.fromisoformat(value)
    except ValueError:
        raise BusinessError(400, "INVALID_DATE", f"{field} is not a calendar date", field) from None


def uk(d: date | None) -> str:
    return d.strftime("%d/%m/%Y") if d else ""


def uk_text(value: str, field: str) -> str:
    """A date as typed into a 10-character ACAS date field, so ACAS itself validates it."""
    if value is None or value == "":
        return ""
    if not isinstance(value, str) or not re.match(r"^\d{4}-\d{2}-\d{2}$", value):
        raise BusinessError(400, "INVALID_DATE", f"{field} must be a date YYYY-MM-DD", field)
    return f"{value[8:10]}/{value[5:7]}/{value[0:4]}"


def digits(value: int, width: int) -> str:
    return str(value).rjust(width, "0")


def amount(value: Decimal, whole: int, places: int) -> str:
    q = value.quantize(Decimal(1).scaleb(-places))
    units, _, frac = f"{q:f}".partition(".")
    return units.rjust(whole, "0") + "." + frac


# ------------------------------------------------------------------------------------------
# Sessions
# ------------------------------------------------------------------------------------------
ST_CODE = re.compile(r"\b(ST\d{3})\b")


class Stock:
    """One `stock` run: Start of Day with the business date, the menu, then X."""

    def __init__(self, day: str | None = None):
        os.makedirs(WORK, exist_ok=True)
        os.makedirs(SPOOL, exist_ok=True)
        for name in os.listdir(SPOOL):
            os.remove(os.path.join(SPOOL, name))
        env = dict(program_env(), ACAS_SPOOL=SPOOL)
        if not os.path.exists(f"{DATA}/error.txt"):
            shutil.copy("/opt/legacy/lib/error.txt", DATA)
        self.day = day or business_date()
        self.s = Session("/opt/legacy/bin/stock", DATA, env)
        self.mark = 0

    def __enter__(self):
        s = self.s
        s.wait(lambda s: s.shows("Start Of Day") and s.cursor == (8, 47), "Start of Day")
        s.send(date.fromisoformat(self.day).strftime("%d/%m/%Y") + CR)
        self.menu()
        return self

    def __exit__(self, kind, exc, tb):
        try:
            if kind is None:
                self.menu()
                self.s.send("X")
                self.s.wait(lambda s: s.shows("press a key"), "end of program")
                self.s.send(CR)
                self.s.wait(lambda s: not s.child.isalive(), "stock to exit")
        finally:
            self.s.close()
        return False

    def menu(self):
        self.s.wait(lambda s: s.shows("Stock Control System Menu") and s.cursor == (6, 44), "the system menu")

    # Submitting a field: wait for the program to react, then for the next field or an error.
    def submit(self, keys: str, ok, what: str, error_at=None, error_text: bool = False):
        """Send keys and wait for the program to react: None when `ok` holds; otherwise, with the
        cursor back at `error_at`, the ST code on the error line (or the whole line)."""
        s = self.s
        mark = s.received
        s.send(keys)

        def settled(scr):
            if scr.received == mark:
                return None
            if ok(scr):
                return "ok"
            if error_at is not None and scr.cursor != error_at:
                return None
            line = scr.row(ERROR_ROW).strip()
            if error_text:
                return line or None
            m = ST_CODE.search(line)
            return m.group(1) if m else None
        result = s.wait(settled, what)
        return None if result == "ok" else result

    def spool(self) -> list[list[str]]:
        """Print jobs since the session started, each as its lines."""
        jobs = []
        for name in sorted(os.listdir(SPOOL)):
            with open(os.path.join(SPOOL, name), "rb") as f:
                raw = f.read().decode("latin-1")
            jobs.append(raw.replace("\f", "\n").replace("\r", "").split("\n"))
        return jobs
