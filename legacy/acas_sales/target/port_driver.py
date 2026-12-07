"""Parity driver for a port: each step is one business operation over the port's HTTP/JSON interface (e5/task.md).

The actions, their inputs and the shape of a step's value are the legacy driver's (driver/acas_sales_driver.py):
{"ok": <the answer's JSON>}, {"refused": {"code", "message"}} for an error answer, or {"interrupted": true} when the
port's connection closed without an answer (the port crashed). `session` and `stay` become the request's `Operator`
and `Operator-Stays` headers. The store faults act on the port's store files in WORKSPACE/data, as the legacy
driver's act on the legacy's data files: the store of `salesled.dat` is `salesled.db` (faults.py).

Protocol: Parity persistent driver, JSON lines on stdin/stdout. CLI: port_driver.py WORKSPACE ACTION 'JSON' (one
step).
"""
import http.client
import json
import os
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import faults  # noqa: E402

URL = os.environ.get("PORT_URL", "http://127.0.0.1:8080")


def _path(text) -> str:
    return urllib.parse.quote(str(text), safe="")


def _without(given: dict, *names: str) -> dict:
    return {k: v for k, v in given.items() if k not in names}


def _query(given: dict) -> str:
    return "?" + urllib.parse.urlencode(given) if given else ""


# action -> (method, path, body) built from the step's input, as the task defines each operation.
ROUTES = {
    # customers (sl010, sl020)
    "customer": lambda i: ("GET", f"/customers/{_path(i['code'])}", None),
    "customer_ledger": lambda i: ("GET", f"/customers/{_path(i['code'])}/ledger", None),
    "create_customer": lambda i: ("POST", "/customers", i),
    "amend_customer": lambda i: ("PATCH", f"/customers/{_path(i['code'])}", _without(i, "code")),
    "delete_customer": lambda i: ("DELETE", f"/customers/{_path(i['code'])}{_query(_without(i, 'code'))}", None),
    # invoices (sl910, sl920) and the invoice runs (sl930, sl050, sl055 + sl060)
    "enter_invoice": lambda i: ("POST", "/invoices", i),
    "amend_invoice": lambda i: ("PATCH", f"/invoices/{_path(i['invoice'])}", _without(i, "invoice")),
    "invoice": lambda i: ("GET", f"/invoices/{_path(i['invoice'])}", None),
    "print_invoices": lambda i: ("POST", "/invoices/print", i),
    "invoice_proof": lambda i: ("POST", "/invoices/proof", i),
    "post_invoices": lambda i: ("POST", "/invoices/post", i),
    # cash (sl080, sl090 + sl095, sl100, sl110, sl115 + sl120)
    "enter_payment": lambda i: ("POST", "/payments", i),
    "payment_proof": lambda i: ("POST", "/payments/proof", i),
    "post_payments": lambda i: ("POST", "/payments/post", i),
    "statement": lambda i: ("POST", "/statements", i),
    "aged_debtors": lambda i: ("POST", "/aged-debtors", i),
    # stock control (st010, st020, st030, st040, st000), as bench/acas_stock/e5/task.md
    "item": lambda i: ("GET", f"/items/{_path(i['stockNumber'])}", None),
    "items": lambda i: ("GET", "/items", None),
    "create_item": lambda i: ("POST", "/items", i),
    "amend_item": lambda i: ("PATCH", f"/items/{_path(i['stockNumber'])}", _without(i, "stockNumber")),
    "delete_item": lambda i: ("DELETE", f"/items/{_path(i['stockNumber'])}", None),
    "renumber_item": lambda i: ("POST", f"/items/{_path(i['stockNumber'])}/renumber", _without(i, "stockNumber")),
    "add_stock": lambda i: ("POST", "/movements/additions", i),
    "deduct_stock": lambda i: ("POST", "/movements/deductions", i),
    "order": lambda i: ("POST", "/orders", i),
    "audit": lambda i: ("GET", "/audit", None),
    "period_end": lambda i: ("POST", "/audit/period-end", i),
    "report": lambda i: ("POST", f"/reports/{_path(i['report'])}", _without(i, "report")),
    "end_of_cycle": lambda i: ("POST", "/end-of-cycle", i),
    "business_date": lambda i: ("GET", "/business-date", None),
    "set_business_date": lambda i: ("PUT", "/business-date", i),
}
FAULTS = {"store_missing": faults.store_missing, "store_readonly": faults.store_readonly,
          "store_restore": faults.store_restore}


def step(action: str, given: dict):
    if action in FAULTS:
        return {"ok": FAULTS[action](given)}
    given = dict(given)
    operator = given.pop("session", "a")
    stays = given.pop("stay", False)
    method, path, body = ROUTES[action](given)
    data = None if body is None else json.dumps(body).encode()
    headers = {"Operator": operator, "Operator-Stays": "true" if stays else "false"}
    if data:
        headers["Content-Type"] = "application/json"
    request = urllib.request.Request(URL + path, data=data, method=method, headers=headers)
    deadline = time.monotonic() + 30
    while True:
        try:
            with urllib.request.urlopen(request, timeout=120) as response:
                raw = response.read()
                return {"ok": json.loads(raw) if raw else None}
        except urllib.error.HTTPError as answer:
            return {"refused": refusal(answer.code, answer.read())}
        except urllib.error.URLError as unreachable:   # not listening: a port restarting after a crash
            if not isinstance(unreachable.reason, ConnectionRefusedError) or time.monotonic() > deadline:
                raise
            time.sleep(0.2)
        except (http.client.RemoteDisconnected, ConnectionResetError):   # the request was taken, no answer came
            return {"interrupted": True}


def refusal(status: int, raw: bytes) -> dict:
    try:
        error = json.loads(raw)["error"]
        return {"code": error["code"], "message": error.get("message") or ""}
    except (ValueError, KeyError, TypeError):
        return {"code": f"HTTP {status}", "message": ""}


def reply(message):
    sys.stdout.write(json.dumps(message, sort_keys=True) + "\n")
    sys.stdout.flush()


def main():
    reply({"protocol": 1, "driver": "acas-sales/1", "subject": os.environ.get("PARITY_SUBJECT", "target"),
           "actions": sorted(set(ROUTES) | set(FAULTS))})
    for line in sys.stdin:
        request = json.loads(line)
        kind, request_id = request.get("type"), request.get("request_id")
        try:
            value = None
            if kind == "begin":
                faults.use_data(os.path.join(request["workspace"], "data"))
            elif kind == "invoke":
                value = step(request["action"], request.get("input") or {})
            reply({"type": "ok", "request_id": request_id, "value": value})
        except Exception as error:  # infrastructure failure, reported as such
            reply({"type": "error", "request_id": request_id, "code": type(error).__name__, "message": str(error)})


if __name__ == "__main__" and len(sys.argv) == 1:
    main()
elif __name__ == "__main__":
    faults.use_data(os.path.join(sys.argv[1], "data"))
    print(json.dumps(step(sys.argv[2], json.loads(sys.argv[3]) if len(sys.argv) > 3 else {}), indent=1))
