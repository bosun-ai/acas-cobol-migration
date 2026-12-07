"""Parity driver for ACAS Stock Control: each step is one business operation, performed on the real ACAS screens.

The operations and their inputs are those of the benchmark contract (e5/task.md), one action each. A step's value is
what the operation showed the user: {"ok": <result>} or {"refused": {"code": ...}}, the legacy message
mapped to the contract's code (the message text itself is free). Each case works on the ACAS data files in its
Parity workspace, so the audit compares the indexed files ACAS leaves there, record by record.

Protocol: Parity persistent driver, JSON lines on stdin/stdout. CLI: acas_driver.py WORKSPACE ACTION 'JSON' (one
step on an existing data directory), printing the value.
"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import acas  # noqa: E402
import items  # noqa: E402
import movements  # noqa: E402
import reports  # noqa: E402


def _body(fields: dict, *drop: str) -> dict:
    return {k: v for k, v in fields.items() if k not in drop}


def _number(fields: dict) -> str:
    """A stock number given in a path: matched after converting it to upper case (task.md, Conventions)."""
    return str(fields["stockNumber"]).upper()


ACTIONS = {
    "item": lambda i: acas.get_item(_number(i)),
    "items": lambda i: {"items": acas.items()},
    "create_item": items.create,
    "amend_item": lambda i: items.amend(_number(i), _body(i, "stockNumber")),
    "delete_item": lambda i: items.delete(_number(i)),
    "renumber_item": lambda i: items.renumber(_number(i), _body(i, "stockNumber")),
    "add_stock": movements.add,
    "deduct_stock": movements.deduct,
    "order": movements.order,
    "audit": lambda i: acas.audit(),
    "period_end": movements.period_end,
    "report": lambda i: reports.run_report(i["report"], _body(i, "report")),
    "end_of_cycle": reports.end_of_cycle,
    "business_date": lambda i: {"date": acas.business_date()},
    "set_business_date": reports.set_business_date,
}


def use_data(directory: str):
    """Point the screens and the exporter at one case's ACAS data files, with scratch space of this driver's own
    (Parity may run several instances at once)."""
    os.environ["ACAS_LEDGERS"] = directory
    acas.DATA = directory
    acas.WORK = "/tmp/acas-adapter/%d" % os.getpid()
    acas.SPOOL = acas.WORK + "/spool"


def step(action: str, given: dict):
    try:
        result = ACTIONS[action](given)
    except acas.BusinessError as refused:
        return {"refused": {"code": refused.code}}
    return {"ok": result}


def reply(message):
    sys.stdout.write(json.dumps(message, sort_keys=True) + "\n")
    sys.stdout.flush()


def main():
    reply({"protocol": 1, "driver": "acas-stock/1", "subject": os.environ.get("PARITY_SUBJECT", "legacy"),
           "actions": sorted(ACTIONS)})
    for line in sys.stdin:
        request = json.loads(line)
        kind, request_id = request.get("type"), request.get("request_id")
        try:
            value = None
            if kind == "begin":
                use_data(os.path.join(request["workspace"], "data"))
            elif kind == "invoke":
                value = step(request["action"], request.get("input") or {})
            reply({"type": "ok", "request_id": request_id, "value": value})
        except Exception as error:  # infrastructure failure, reported as such
            reply({"type": "error", "request_id": request_id, "code": type(error).__name__, "message": str(error)})


if __name__ == "__main__" and len(sys.argv) == 1:
    main()
elif __name__ == "__main__":
    use_data(sys.argv[1])
    print(json.dumps(step(sys.argv[2], json.loads(sys.argv[3]) if len(sys.argv) > 3 else {}), indent=1))
