"""Reading ACAS print jobs: printed invoices (sl930), the invoice proof (sl050), the posting report (sl060). Pure text;
the wall-clock time some of them carry is not read."""
from __future__ import annotations

import re

from screens import amount

MONEY = r"-?[\d,]*\.\d\d-?"


def _uk_iso(text: str) -> str:
    return f"{text[6:10]}-{text[3:5]}-{text[0:2]}"


INVOICE_LINE = re.compile(r"^(?P<item>\S.{12}) (?P<description>.{31})\s*(?P<quantity>\d+)\s+(?P<cost>" + MONEY +
                          r")\s+(?:(?P<discount>\d+\.\d\d)\s+)?(?P<net>" + MONEY + r")\s+(?P<vat>" + MONEY + r")\s*$")


def parse_printed_invoices(lines: list[str]) -> list[dict]:
    """The invoices of an sl930 print job: number, account, order, reference, lines and total due."""
    invoices, current, in_lines = [], None, False
    for line in lines:
        m = re.search(r"Inv:\s+(\d+)", line)
        if m:
            current = {"invoice": int(m.group(1)), "lines": []}
            invoices.append(current)
            in_lines = False
            continue
        if current is None:
            continue
        for label, key in (("Order:", "order"), ("Ref :", "reference"), ("A/C :", "account")):
            if label in line:
                current[key] = line.split(label, 1)[1].strip()
        if line.startswith("Product Code"):
            in_lines = True
            continue
        m = INVOICE_LINE.match(line) if in_lines else None
        if m:
            current["lines"].append({"item": m["item"].strip(), "description": m["description"].strip(),
                                     "quantity": int(m["quantity"]), "unitPrice": amount(m["cost"]),
                                     "discount": m["discount"], "net": amount(m["net"]), "vat": amount(m["vat"])})
        m = re.search(r"Total Due:\s+(" + MONEY + ")", line)
        if m:
            current["totalDue"] = amount(m.group(1))
            in_lines = False
    return invoices


PROOF_ENTRY = re.compile(r"^\s+(?P<number>\d+) (?P<date>\d\d/\d\d/\d{4}) (?P<customer>\S+)\s+(?P<name>.*?)\s{2,}"
                         r"(?P<type>Receipt|Invoice|Credit Note|Pro-Forma)\s+(?P<goods>" + MONEY + r")\s+"
                         r"(?P<net>" + MONEY + r")\s+(?P<vat>" + MONEY + r")\s+(?P<gross>" + MONEY + r")\s*$")
PROOF_ANALYSIS = re.compile(r"^\s+Analysis\s+(?P<code>\S+)\s+Value\s+(?P<value>" + MONEY + r")\s+Vat Code (?P<vat>\d)")
PROOF_TOTALS = re.compile(r"^\s+Total (?P<kind>Receipts|Invoices|Credit Notes)" + (r"\s+(" + MONEY + ")") * 7)
VAT_ROW = re.compile(r"^Vat Code (?P<code>\d)\s+(?P<rate>[\d.]+)%" + (r"\s+(" + MONEY + ")") * 3)


def parse_proof(lines: list[str]) -> dict:
    entries, totals, vat = [], {}, []
    for line in lines:
        m = PROOF_ENTRY.match(line)
        if m:
            entries.append({"number": int(m["number"]), "date": _uk_iso(m["date"]), "customer": m["customer"],
                            "name": m["name"].strip(), "type": m["type"], "goods": amount(m["goods"]),
                            "net": amount(m["net"]), "vat": amount(m["vat"]), "gross": amount(m["gross"]),
                            "analysis": []})
            continue
        m = PROOF_ANALYSIS.match(line)
        if m and entries:
            entries[-1]["analysis"].append({"code": m["code"], "value": amount(m["value"]), "vat": int(m["vat"])})
            continue
        m = re.match(r"^\s+Late Charge\s+(" + MONEY + ")", line)
        if m and entries:
            entries[-1]["lateCharge"] = amount(m.group(1))
            continue
        m = PROOF_TOTALS.match(line)
        if m:
            names = ["goods", "discount", "promptPay", "carriage", "net", "vat", "gross"]
            totals[m["kind"]] = {n: amount(v) for n, v in zip(names, m.groups()[1:])}
            continue
        m = VAT_ROW.match(line)
        if m:
            vat.append({"code": int(m["code"]), "rate": m["rate"], "receipts": amount(m.group(3)),
                        "invoices": amount(m.group(4)), "creditNotes": amount(m.group(5))})
    return {"entries": entries, "totals": totals, "vat": vat}


POSTING_ENTRY = re.compile(r"^\s+(?P<number>\d+) (?P<date>\d\d/\d\d/\d{4}) (?P<customer>\S+)\s+(?P<name>.*?)\s{2,}"
                           r"(?P<type>Receipt|Invoice|Credit Note|Pro-Forma)\s+(?P<old>" + MONEY + r")\s+"
                           r"(?P<new>" + MONEY + r")\s+(?:(?P<deduction>" + MONEY + r")\s+)?(?P<net>" + MONEY +
                           r")\s+(?P<vat>" + MONEY + r")\s+(?P<gross>" + MONEY + r")\s*$")
POSTING_TOTAL = re.compile(r"^\s+Total\s+Posted (?P<kind>Receipts|Invoices|Credit Notes)" +
                           (r"\s+(" + MONEY + ")") * 3)


def parse_posting(lines: list[str]) -> dict:
    entries, totals = [], {}
    for line in lines:
        m = POSTING_ENTRY.match(line)
        if m:
            entries.append({"number": int(m["number"]), "date": _uk_iso(m["date"]), "customer": m["customer"],
                            "name": m["name"].strip(), "type": m["type"], "oldBalance": amount(m["old"]),
                            "newBalance": amount(m["new"]), "deduction": amount(m["deduction"] or ""),
                            "net": amount(m["net"]), "vat": amount(m["vat"]), "gross": amount(m["gross"])})
            continue
        m = POSTING_TOTAL.match(line)
        if m:
            totals[m["kind"]] = {"net": amount(m.group(2)), "vat": amount(m.group(3)), "gross": amount(m.group(4))}
            continue
        m = re.match(r"^\s+Total\s+Amount Late Deductions\s+(" + MONEY + ")", line)
        if m:
            totals["lateDeductions"] = amount(m.group(1))
    return {"entries": entries, "totals": totals}


# ------------------------------------------------------------------------------------------------
# Cash
# ------------------------------------------------------------------------------------------------
PAYMENT_ENTRY = re.compile(r"^\s+(?P<batch>\d+/\d+) (?P<type>\S) (?P<date>\d\d/\d\d/\d{4}) (?P<customer>\S+) "
                           r"(?P<name>.*?)\s{2,}(?P<value>" + MONEY + r")\s+(?P<approp>" + MONEY + r")"
                           r"(?:\s+(?P<deduction>" + MONEY + r"))?\s*$")
APPROPRIATION = re.compile(r"^\s{40,}(?P<invoice>\d+) (?P<date>\d\d/\d\d/\d{4})\s+(?P<approp>" + MONEY + r")\s+"
                           r"(?P<balance>" + MONEY + r")\s*$")
CASH_TOTAL = re.compile(r"^\s+(Payments|Appropriations|Unapplied Cash|Deductions Taken)\s+(" + MONEY + r")\s*$")


def parse_payment_proof(lines: list[str]) -> dict:
    """sl095: each payment with its appropriations, and the payment and journal totals."""
    payments, totals, section = [], {}, "payments"
    for line in lines:
        m = PAYMENT_ENTRY.match(line)
        if m:
            payments.append({"batch": m["batch"], "type": m["type"], "date": _uk_iso(m["date"]),
                             "customer": m["customer"], "name": m["name"].strip(), "value": amount(m["value"]),
                             "appropriated": amount(m["approp"]), "deduction": amount(m["deduction"] or ""),
                             "appropriations": []})
            continue
        m = APPROPRIATION.match(line)
        if m and payments:
            payments[-1]["appropriations"].append({"invoice": int(m["invoice"]), "date": _uk_iso(m["date"]),
                                                   "appropriated": amount(m["approp"]),
                                                   "balance": amount(m["balance"])})
            continue
        if "Journal Totals" in line:
            section = "journals"
        m = CASH_TOTAL.match(line)
        if m:
            totals.setdefault(section, {})[m.group(1)] = amount(m.group(2))
    return {"payments": payments, "totals": totals}


CASH_POSTING_AMOUNTS = ("old", "new", "payment", "deduction", "apportioned")
CASH_POSTING = re.compile(r"^\s+(?P<batch>\d+/\d+) (?P<date>\d\d/\d\d/\d{4}) (?P<customer>\S+) (?P<name>.*?)\s{2,}"
                          r"(?P<type>Payment|Journal\S*)"
                          + "".join(r"\s+(?P<%s>" % name + MONEY + ")" for name in CASH_POSTING_AMOUNTS) + r"\s*$")
CASH_POSTING_TOTAL = re.compile(r"^\s+(Payment|Journal) Totals" + (r"\s+(" + MONEY + ")") * 3)


def parse_cash_posting(lines: list[str]) -> dict:
    """sl100: each payment posted with the customer's old and new balance, and the totals."""
    entries, totals = [], {}
    for line in lines:
        m = CASH_POSTING.match(line)
        if m:
            entries.append({"batch": m["batch"], "date": _uk_iso(m["date"]), "customer": m["customer"],
                            "name": m["name"].strip(), "type": m["type"], "oldBalance": amount(m["old"]),
                            "newBalance": amount(m["new"]), "payment": amount(m["payment"]),
                            "deduction": amount(m["deduction"]), "apportioned": amount(m["apportioned"])})
            continue
        m = CASH_POSTING_TOTAL.match(line)
        if m:
            totals[m.group(1).lower() + "s"] = {"payment": amount(m.group(2)), "deduction": amount(m.group(3)),
                                                "apportioned": amount(m.group(4))}
    return {"entries": entries, "totals": totals}


AGES = (("current", 75, 86), ("days30", 86, 97), ("days60", 97, 108), ("days90", 108, 119))


def _aged_amounts(line: str) -> dict:
    row = line.ljust(132)
    return {name: amount(row[a:b]) for name, a, b in AGES} | {"payments": amount(row[119:132].strip(" <>"))}


def parse_aged_debtors(lines: list[str]) -> dict:
    """sl120: each customer's open items by age and balance line, and the account statistics (label: values)."""
    customers, statistics, in_statistics = [], {}, False
    for line in lines:
        if "Account Statistics" in line:
            in_statistics = True
            continue
        if in_statistics:
            m = re.match(r"^((?:[A-Za-z%:&.]+ ?)+?)\s{2,}(.+)$", line.strip())
            if m and re.match(r"[\d.,-]+$", m.group(2).split()[0]):
                statistics[m.group(1).strip()] = [amount(v) if "." in v else v.replace(",", "")
                                                  for v in m.group(2).split()]
            continue
        row = line.ljust(132)
        dated = re.search(r"\d\d/\d\d/\d{4}", row[64:74])
        if re.match(r"^\S", line) and row[54:63].strip().isdigit() and dated:
            customers.append({"customer": row[0:8].strip(), "name": row[9:40].strip(), "telephone":
                              row[41:54].strip() or None, "items": []})
        if customers and dated:
            number = row[54:63].strip()
            customers[-1]["items"].append({"invoice": int(number) if number else None,
                                           "date": _uk_iso(row[64:74].strip())} | _aged_amounts(line))
            continue
        m = re.search(r"Terms:\s*(\d+)\s+Credit Limit:\s*([\d,]+)\s+Balance:((?:\s+" + MONEY + "){6})", line)
        if m and customers:
            names = ("balance", "current", "days30", "days60", "days90", "payments")
            customers[-1] |= {"terms": int(m.group(1)), "creditLimit": m.group(2).replace(",", "")} | {
                name: amount(value) for name, value in zip(names, m.group(3).split())}
    return {"customers": customers, "statistics": statistics}


STATEMENT_ACCOUNT = re.compile(r"(\d\d/\d\d/\d{4})\s+(\d\d/\d\d/\d{4})\s+(\S+)\s*$")  # beside an address line
STATEMENT_ITEM = re.compile(r"^\s+(?P<number>\d+)\s+(?P<date>\d\d/\d\d/\d{4}) (?P<description>.+?)\s{2,}"
                            r"(?P<amount>" + MONEY + r")\s+\d+\s+(?P<remittance>" + MONEY + r")\s*$")
STATEMENT_AGES = re.compile(r"^" + (r"\s*(" + MONEY + ")") * 6 + r"\s*$")


def parse_statements(lines: list[str]) -> list[dict]:
    """sl110: each customer's statement: account, its items and the ageing line (current, 30, 60, 90 days,
    balance, remittance total)."""
    statements = []
    for line in lines:
        m = STATEMENT_ACCOUNT.search(line)
        if m:
            statements.append({"account": m.group(3), "date": _uk_iso(m.group(1)), "items": []})
            continue
        m = STATEMENT_ITEM.match(line)
        if m and statements:
            statements[-1]["items"].append({"number": int(m["number"]), "date": _uk_iso(m["date"]),
                                            "description": m["description"].strip(), "amount": amount(m["amount"]),
                                            "remittance": amount(m["remittance"])})
            continue
        m = STATEMENT_AGES.match(line)
        if m and statements:
            names = ("current", "days30", "days60", "days90", "balance", "remittance")
            statements[-1] |= {name: amount(value) for name, value in zip(names, m.groups())}
    return statements
