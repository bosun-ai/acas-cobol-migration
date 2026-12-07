"""Smoke flow on the real ACAS screens: a stocked sales invoice through to the General Ledger.

sl910 invoice for 5 x BRKT-SHLF-200 to ACME01 -> stock and stock audit -> sl930 invoice print ->
sl050 proof -> sl055/sl060 post -> customer enquiry, posting.dat, batch.dat -> gl051 proof ->
gl070/gl071/gl072 posting -> ledger.dat.

Runs in the acas-sales-legacy image on a copy of the seed:
  docker run --rm -v $PWD/bench/acas_sales/driver:/drv -v OUT:/out acas-sales-legacy:0 python3 /drv/flow_smoke.py /out
Writes OUT/transcript.txt (every screen the flow waited on, and the file state between steps), OUT/spool/ (the
printed reports) and OUT/data/ (the data files at the end).
"""
from __future__ import annotations

import csv
import hashlib
import os
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, "/opt/legacy/driver")
from menus import back_to_menu, choose, data_env, leave, open_menu  # noqa: E402
from screen import CR, Session  # noqa: E402

OUT = sys.argv[1]
DATA, SPOOL, DATE = "/tmp/flow/data", OUT + "/spool", "15/06/2026"
ITEM, CUSTOMER = "BRKT-SHLF-200", "ACME014"          # ACME01 with its check digit
log = open(f"{OUT}/transcript.txt", "w")


def note(title: str, body: str = ""):
    log.write(f"\n===== {title}\n{body}\n")
    log.flush()


def screen(s: Session, title: str):
    note(f"screen: {title}", s.dump())


# --- state read back from the files ---------------------------------------------------------
def stock_export() -> dict[str, list[dict[str, str]]]:
    out = tempfile.mkdtemp()
    env = dict(data_env(DATA), STKOUT=out, STKSEP="TAB", COB_LS_VALIDATE="false")
    done = subprocess.run(["/opt/legacy/bin/stkexport"], cwd=DATA, env=env, capture_output=True, text=True)
    if done.returncode != 0:
        raise RuntimeError(f"stkexport failed: {done.stdout}{done.stderr}")
    tables = {}
    for name in ("items", "audit"):
        with open(f"{out}/{name}.csv", newline="") as f:
            tables[name] = list(csv.DictReader(f, delimiter="\t", quoting=csv.QUOTE_NONE))
    shutil.rmtree(out)
    return tables


def relative_records(name: str) -> list[str]:
    """Records of a GnuCOBOL relative file: each slot is an 8-byte length then the record."""
    path = f"{DATA}/{name}"
    if not os.path.exists(path):
        return []
    raw, records, at = open(path, "rb").read(), [], 0
    while at + 8 <= len(raw):
        size = int.from_bytes(raw[at:at + 8], "little")
        records.append(raw[at + 8:at + 8 + size].decode("latin-1").rstrip("\0"))
        at += 8 + size
    return [r for r in records if r.strip()]


def files() -> str:
    rows = []
    for name in sorted(os.listdir(DATA)):
        path = f"{DATA}/{name}"
        if os.path.isfile(path):
            digest = hashlib.md5(open(path, "rb").read()).hexdigest()[:12]
            rows.append(f"  {name:16} {os.path.getsize(path):7} bytes  md5 {digest}")
    return "\n".join(rows)


def state(title: str):
    tables = stock_export()
    item = next(r for r in tables["items"] if r["stock_number"] == ITEM)
    audit = [r for r in tables["audit"] if ITEM in "".join(r.values())]
    note(f"state: {title}",
         f"{ITEM} quantity_held={item['quantity_held']} period_deductions={item['period_deductions']}\n"
         f"stock audit records for {ITEM}: {audit}\n"
         f"posting.dat records: {relative_records('posting.dat')}\n"
         f"files:\n{files()}")


# --- the flow -------------------------------------------------------------------------------
def enter_invoice(s: Session):
    choose(s, "D", "Invoicing Data Entry")
    s.field(5, 49, DATE)
    s.field(6, 52, CUSTOMER)
    s.field(6, 69, "REF1")
    s.field(7, 69, "ORD1")
    s.field(10, 7, "2", what="type 2 = account")
    s.field(16, 2, ITEM)
    s.field(16, 53, "00005", what="quantity")
    s.field(16, 72, "", what="discount")
    s.field(16, 79, "1", what="VAT code 1 (20%)")
    s.at(17, 2, "second line")
    screen(s, "sl910 invoice line entered")
    s.send(" " * 13 + CR)                       # blank product ends the lines
    for row, col in [(14, 72), (16, 26), (16, 41), (17, 26), (17, 72)]:
        s.field(row, col, "", what="totals screen")
    s.at(19, 77, "Invoice Ok to Store")
    screen(s, "sl910 totals, ok to store")
    s.send(CR)
    s.field(24, 60, "N", what="Enter Further Invoices")
    back_to_menu(s, "sales")


def print_invoices(s: Session):
    choose(s, "T", "Invoicing Menu")
    s.at(5, 43, "invoicing menu")
    s.send("7")
    s.field(7, 44, "", what="Print or Re-Print")
    s.field(9, 38, "", what="Any amended invoices")
    s.at(5, 43, "invoicing menu")
    s.send("9")
    back_to_menu(s, "sales")


def printed(s: Session, key: str, what: str):
    """Run a menu entry that only prints a report, and wait for the report in the spool."""
    before = len(os.listdir(SPOOL))
    s.send(key)
    s.wait(lambda s: len(os.listdir(SPOOL)) > before, what)
    back_to_menu(s, "sales")


def post_invoices(s: Session):
    s.send("G")                                 # sl055 (extract to openitm2) runs unattended, then sl060
    s.wait(lambda s: s.shows("OK to post Sales transactions") or s.shows("Note error"), "sl060 or an error")
    screen(s, "sl055 done, sl060 asks")
    if s.shows("Note error"):
        raise SystemExit("sl055 stopped with an error")
    s.field(8, 55, "YES")
    back_to_menu(s, "sales")


def customer_enquiry(s: Session):
    choose(s, "C", "Sales Ledger Enquiry")
    s.field(3, 51, CUSTOMER)
    s.wait(lambda s: s.shows("'E'nd"), "enquiry result")
    screen(s, "sl020 customer enquiry")
    s.send("E")
    back_to_menu(s, "sales")


def gl_proof(g: Session):
    choose(g, "F", "Batch Amendment / Reporting Functions")
    before = len(os.listdir(SPOOL))
    g.field(8, 43, "2", what="proof all batches")
    g.wait(lambda g: len(os.listdir(SPOOL)) > before and g.cursor == (8, 43), "gl051 proof report")
    g.send("9" + CR)
    back_to_menu(g, "general")


def gl_post(g: Session):
    """gl070 checks the cycle's batches; only when none is open does general.cbl go on to gl071 and gl072."""
    choose(g, "H", "Transaction Posting")
    g.at(22, 46, "batch status, next screen")
    screen(g, "gl070 batch status")
    g.send("N" + CR)
    g.at(22, 22, "Type return to exit")
    g.send(CR)
    back_to_menu(g, "general")


def session(program: str, *steps):
    s = open_menu(program, DATA, DATE)
    for step in steps:
        step(s)
    leave(s)


def sales(*steps):
    session("sales", *steps)


def main():
    shutil.rmtree("/tmp/flow", ignore_errors=True)
    shutil.rmtree(SPOOL, ignore_errors=True)
    shutil.copytree("/opt/legacy/seed", DATA)
    os.makedirs(SPOOL, exist_ok=True)
    os.environ["ACAS_SPOOL"] = SPOOL
    state("seed")

    # One menu session per step: a running menu holds system.dat open, so the files are read between sessions.
    sales(enter_invoice)
    state("after sl910 invoice entry")
    sales(print_invoices, lambda s: printed(s, "F", "sl050 invoice proof report"))
    state("after sl930 print and sl050 proof")
    sales(post_invoices, customer_enquiry)
    state("after sl055/sl060 posting")
    session("general", gl_proof, gl_post)
    state("after gl051 proof and gl070 posting")

    shutil.copytree(DATA, OUT + "/data", dirs_exist_ok=True)
    note("done")


if __name__ == "__main__":
    main()
