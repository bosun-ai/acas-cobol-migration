"""The Stock Control operations, screen first (stock_screens.py: the stock case's operations forked so that ACAS, not
the driver, answers every input a screen field can take), with their refusals in this driver's form.

An operation refused on its screens carries ACAS's message and code (stock_screens); the enquiries that read the
files through the exporter (`item`, `items`, `audit`) keep the stock case's names for what they cannot find
(ITEM_NOT_FOUND, with no message: no screen showed one).
"""
from __future__ import annotations

import acas
import stock_screens
from sales import Refused

ACTIONS = stock_screens.ACTIONS


def run(action: str, given: dict, system_file_held: bool):
    """One stock operation. `system_file_held` is kept for the caller's signature: `stock` itself says, on starting,
    that another operator holds the system file (stock_screens.StockRun)."""
    try:
        return ACTIONS[action](given)
    except acas.BusinessError as refused:
        raise Refused(refused.code, "") from None
