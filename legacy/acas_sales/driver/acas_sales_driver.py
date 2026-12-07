"""Parity driver for ACAS Sales + Stock: each step is one business operation, performed on the real ACAS screens.

A step's value is what the operation showed the operator: {"ok": <result>}, or {"refused": {"code", "message"}}
with ACAS's message line(s) verbatim and trimmed (several joined by " / ", in the order shown) and the code the
first message carries; a refusal without a coded message has the driver's name for it (README, "Refusal codes").
Each case works on the ACAS data files in its Parity workspace (WORKSPACE/data).

Every action takes two optional inputs besides its own: `session`, the operator ("a", the default, or "b"), and
`stay`, true to leave that operator at the Sales Ledger menu after the step, holding the system file, so another
operator's steps run while it is in (sales.py). A step whose program was ended by a signal from outside (a crash the
proof injects) is {"interrupted": true}: the operator saw the program vanish, with no answer. The stock operations are the stock case's (bench/acas_stock/driver,
imported unchanged); they run the `stock` program, which needs the system file too.

Protocol: Parity persistent driver, JSON lines on stdin/stdout. CLI: acas_sales_driver.py DATA_DIR ACTION 'JSON'
(one step on an existing data directory), printing the value.
"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cash  # noqa: E402
import customers  # noqa: E402
import faults  # noqa: E402
import invoices  # noqa: E402
import runs  # noqa: E402
import sales  # noqa: E402
import stock  # noqa: E402

SALES = {
    "customer": customers.get,
    "customer_ledger": customers.ledger,
    "create_customer": customers.create,
    "amend_customer": customers.amend,
    "delete_customer": customers.delete,
    "enter_invoice": invoices.enter,
    "amend_invoice": invoices.amend,
    "invoice": invoices.get,
    "print_invoices": runs.print_invoices,
    "invoice_proof": runs.invoice_proof,
    "post_invoices": runs.post_invoices,
    "enter_payment": cash.enter_payment,
    "payment_proof": cash.payment_proof,
    "post_payments": cash.post_payments,
    "aged_debtors": cash.aged_debtors,
    "statement": cash.statement,
}
FAULTS = {"store_missing": faults.store_missing, "store_readonly": faults.store_readonly,
          "store_restore": faults.store_restore}
ACTIONS = sorted(set(SALES) | set(stock.ACTIONS) | set(FAULTS))


def step(action: str, given: dict):
    given = dict(given)
    if action in FAULTS:
        return {"ok": FAULTS[action](given)}
    operator = sales.operator(given.pop("session", "a"))
    stay = given.pop("stay", False)
    if not isinstance(stay, bool):
        raise ValueError("stay takes true or false")
    try:
        if action in SALES:
            value = {"ok": _at_sales_menu(operator, SALES[action], given)}
        else:
            operator.leave()                               # one program at a time on a terminal
            value = {"ok": stock.run(action, given, any(o.at_menu for o in sales.OPERATORS.values()))}
    except sales.Refused as refused:
        value = {"refused": {"code": refused.code, "message": refused.message}}
    except Exception:
        if not _interrupted():
            raise
        value = {"interrupted": True}
    if not stay:
        try:
            operator.leave()
        except Exception:                                  # killed while writing the system record at X
            if not _interrupted():
                raise
            value = {"interrupted": True}
    return value


def _interrupted() -> bool:
    """Whether the step's program ended by a signal it did not get from the driver."""
    for operator in sales.OPERATORS.values():
        operator.abandon()
    latest = sales.Terminal.latest
    return latest is not None and latest.killed_by is not None


def _at_sales_menu(operator, operation, given):
    t = operator.sales()
    try:
        return operation(t, given)
    except invoices.Stuck:
        operator.abandon()                 # the screen has no way out: the operator closes the terminal
        raise
    except sales.Refused:
        raise
    except Exception:
        operator.abandon()
        raise


def reply(message):
    sys.stdout.write(json.dumps(message, sort_keys=True) + "\n")
    sys.stdout.flush()


def main():
    reply({"protocol": 1, "driver": "acas-sales/1", "subject": os.environ.get("PARITY_SUBJECT", "legacy"),
           "actions": ACTIONS})
    for line in sys.stdin:
        request = json.loads(line)
        kind, request_id = request.get("type"), request.get("request_id")
        try:
            value = None
            if kind == "begin":
                sales.use_data(os.path.join(request["workspace"], "data"))
            elif kind == "invoke":
                value = step(request["action"], request.get("input") or {})
            elif kind == "end":
                sales.leave_all()
            reply({"type": "ok", "request_id": request_id, "value": value})
        except Exception as error:  # infrastructure failure, reported as such
            for operator in sales.OPERATORS.values():
                operator.abandon()
            reply({"type": "error", "request_id": request_id, "code": type(error).__name__, "message": str(error)})


if __name__ == "__main__" and len(sys.argv) == 1:
    main()
elif __name__ == "__main__":
    sales.use_data(sys.argv[1])
    try:
        print(json.dumps(step(sys.argv[2], json.loads(sys.argv[3]) if len(sys.argv) > 3 else {}), indent=1))
    finally:
        sales.leave_all()
