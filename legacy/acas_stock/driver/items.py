"""Stock item maintenance through st010 (menu B): create, amend, delete, renumber."""
from __future__ import annotations


from acas import (CR, TAB, BusinessError, Stock, amount, count, digits, find_item, get_item, invalid,
                  money, text, uk_text)

ESC = "\x1b"
FUNCTION_MENU = (7, 43)
KEY = (4, 21)
BLOCK = (5, 7)
RETAIL, COST, VALUE, ESCAPE = (13, 17), (13, 57), (14, 17), (19, 76)

# The item block (screen display-01) in Tab order: position, width, contract field.
BLOCK_FIELDS = [
    ((5, 7), 32, "description"), ((5, 57), 10, "location"),
    ((6, 16), 7, "supplier1"), ((6, 32), 7, "supplier2"), ((6, 57), 7, "supplier3"),
    ((7, 21), 6, "quantityHeld"), ((7, 61), 6, "onOrder"),
    ((8, 21), 6, "reorderPoint"), ((8, 61), 6, "backOrdered"),
    ((9, 21), 6, "reorderQuantity"), ((9, 61), 6, "salesOrdersOutstanding"),
    ((10, 21), 2, "salesAnalysisCode"), ((10, 57), 2, "purchaseAnalysisCode"),
    ((11, 21), 1, "servicesOnly"), ((12, 17), 10, "dateOrdered"), ((12, 57), 10, "dateDue"),
]
EDITABLE = {name for _, _, name in BLOCK_FIELDS} | {"retailPrice", "averageCost", "stockValue"}


def _block_error(message: str) -> BusinessError:
    if "Supplier not found" in message or "ST101" in message or "ST103" in message:
        return BusinessError(400, "SUPPLIER_NOT_FOUND", "a supplier is not on the purchase ledger")
    if "ST110" in message or "ST111" in message:
        return BusinessError(400, "UNKNOWN_ANALYSIS_CODE", message.strip())
    if "ST005" in message:
        return BusinessError(400, "INVALID_DATE", "a date is not a valid calendar date")
    raise RuntimeError(f"unexpected item screen message: {message!r}")


def _screen_values(fields: dict) -> dict[str, str]:
    """Contract fields as the text typed into each screen field, validated for width and type."""
    typed = {}
    for _, width, name in BLOCK_FIELDS:
        value = fields.get(name)
        if name in ("quantityHeld", "onOrder", "reorderPoint", "backOrdered", "reorderQuantity",
                    "salesOrdersOutstanding"):
            typed[name] = digits(count(value or 0, name), width)
        elif name == "servicesOnly":
            if not isinstance(value, bool):
                raise invalid(name, "servicesOnly must be true or false")
            typed[name] = "Y" if value else "N"
        elif name in ("dateOrdered", "dateDue"):
            typed[name] = uk_text(value, name).ljust(width)
        else:
            typed[name] = text(value, name, width).ljust(width)
    typed["retailPrice"] = amount(money(fields.get("retailPrice") or "0", "retailPrice", 7, 2), 7, 2)
    typed["averageCost"] = amount(money(fields.get("averageCost") or "0", "averageCost", 7, 4), 7, 4)
    typed["stockValue"] = amount(money(fields.get("stockValue") or "0", "stockValue", 9, 2), 9, 2)
    return typed


def _defaults() -> dict:
    return {name: None for name in EDITABLE} | {
        "servicesOnly": False, "quantityHeld": 0, "onOrder": 0, "reorderPoint": 0, "backOrdered": 0,
        "reorderQuantity": 0, "salesOrdersOutstanding": 0,
        "retailPrice": "0.00", "averageCost": "0.0000", "stockValue": "0.00"}


def _fill_block(st: Stock, typed: dict[str, str]) -> BusinessError | None:
    """Type every field of the item block and the three money fields; leaves the cursor at the
    escape code. Returns the business error when ACAS refuses the block."""
    s = st.s
    for i, (pos, _, name) in enumerate(BLOCK_FIELDS[:-1]):
        s.field(*pos, typed[name], TAB, what=f"item field {name}")
    s.at(*BLOCK_FIELDS[-1][0], "item field dateDue")
    message = st.submit(typed["dateDue"] + CR, lambda x: x.cursor == RETAIL, "the retail price field",
                        error_at=BLOCK, error_text=True)
    if message:
        return _block_error(message)
    s.send(typed["retailPrice"] + CR)
    s.field(*COST, typed["averageCost"])
    s.at(*VALUE, "the stock value field")
    message = st.submit(typed["stockValue"] + CR, lambda x: x.cursor == ESCAPE, "the escape code",
                        error_at=BLOCK, error_text=True)       # dates are checked after the money
    return _block_error(message) if message else None


def _leave_to_menu(st: Stock):
    """From the stock number field of any st010 function back to the system menu."""
    s = st.s
    s.field(*KEY, " " * 13, what="the stock number field")
    s.at(*FUNCTION_MENU, "the st010 function menu")
    s.send("9")


def _open(st: Stock, function: str):
    s = st.s
    s.send("B")
    s.at(*FUNCTION_MENU, "the st010 function menu")
    s.send(function)
    s.at(*KEY, "the stock number field")


def create(body: dict) -> dict:
    stock_number = text(body.get("stockNumber"), "stockNumber", 13, required=True, upper=True)
    abbrev = text(body.get("abbrev"), "abbrev", 7, required=True, upper=True)
    unknown = set(body) - EDITABLE - {"stockNumber", "abbrev"}
    if unknown:
        raise invalid(sorted(unknown)[0], f"unknown field {sorted(unknown)[0]}")
    typed = _screen_values(_defaults() | {k: v for k, v in body.items() if k in EDITABLE})
    error = None
    with Stock() as st:
        s = st.s
        _open(st, "1")
        s.send(stock_number.ljust(13) + CR)
        s.at(4, 57, "the abbreviated stock number field")
        code = st.submit(abbrev.ljust(7) + CR, lambda x: x.cursor == BLOCK, "the item block", error_at=KEY)
        if code == "ST113":            # ACAS shows ST113 when the stock number is on file
            error = BusinessError(409, "DUPLICATE_STOCK_NUMBER", f"stock number {stock_number} is already on file")
        elif code == "ST116":          # and ST116 when the abbreviated number is
            error = BusinessError(409, "DUPLICATE_ABBREV", f"abbreviated number {abbrev} is already on file")
        elif code:
            raise RuntimeError(f"unexpected {code} after the stock numbers")
        else:
            error = _fill_block(st, typed)
            if error:
                s.send(ESC)
            else:
                s.send(CR)                      # escape code S: save
        _leave_to_menu(st)
    if error:
        raise error
    return get_item(stock_number)


def amend(stock_number: str, body: dict) -> dict:
    current = find_item(stock_number.upper())
    if not current:
        raise BusinessError(404, "ITEM_NOT_FOUND", f"stock number {stock_number} not on file")
    unknown = set(body) - EDITABLE
    if unknown:
        raise invalid(sorted(unknown)[0], f"field {sorted(unknown)[0]} cannot be amended")
    typed = _screen_values({k: current[k] for k in EDITABLE} | body)
    error = None
    with Stock() as st:
        s = st.s
        _open(st, "2")
        code = st.submit(current["stockNumber"].ljust(13) + CR, lambda x: x.cursor == BLOCK, "the item block",
                         error_at=KEY)
        if code:
            raise RuntimeError(f"unexpected {code} opening {stock_number} for amendment")
        error = _fill_block(st, typed)
        s.send(ESC if error else CR)
        _leave_to_menu(st)
    if error:
        raise error
    return get_item(current["stockNumber"])


def delete(stock_number: str):
    error = None
    with Stock() as st:
        s = st.s
        _open(st, "3")
        code = st.submit(stock_number.upper().ljust(13) + CR, lambda x: x.cursor == ESCAPE, "the delete action",
                         error_at=KEY)
        if code == "ST114":
            error = BusinessError(404, "ITEM_NOT_FOUND", f"stock number {stock_number} not on file")
        elif code == "ST107":
            error = BusinessError(409, "ITEM_HAS_STOCK_OR_ORDERS",
                                  "the item has stock held, on order or back ordered")
        elif code:
            raise RuntimeError(f"unexpected {code} on delete")
        else:
            s.send(CR)                          # escape code D: delete
            s.at(22, 44, "the delete confirmation")
            s.send("Y" + CR)
        _leave_to_menu(st)
    if error:
        raise error


def renumber(stock_number: str, body: dict) -> dict:
    if set(body) - {"newStockNumber", "newAbbrev"}:
        raise invalid(sorted(set(body) - {"newStockNumber", "newAbbrev"})[0], "unknown field")
    new_number = text(body.get("newStockNumber"), "newStockNumber", 13, required=True, upper=True)
    new_abbrev = text(body.get("newAbbrev"), "newAbbrev", 7, required=True, upper=True)
    error = None
    with Stock() as st:
        s = st.s
        _open(st, "4")
        code = st.submit(stock_number.upper().ljust(13) + CR, lambda x: x.cursor == (16, 21),
                         "the new stock number field", error_at=KEY)
        if code == "ST114":
            error = BusinessError(404, "ITEM_NOT_FOUND", f"stock number {stock_number} not on file")
        elif code == "ST109":
            error = BusinessError(409, "ITEM_HAS_ORDERS", "the item has quantities on order or back ordered")
        elif code:
            raise RuntimeError(f"unexpected {code} on renumber")
        else:
            s.send(new_number.ljust(13) + CR)
            s.field(16, 57, new_abbrev.ljust(7))
            s.at(*ESCAPE, "the renumber action")
            s.send(CR)                          # escape code R: renumber
            s.at(22, 47, "the renumber confirmation")
            code = st.submit("Y" + CR, lambda x: x.cursor == KEY, "the renumbered record", error_at=(16, 21))
            if code == "ST117":
                error = BusinessError(409, "ALREADY_ON_FILE", "the new stock number or abbreviation is on file")
                s.send(" " * 13 + CR)
            elif code:
                raise RuntimeError(f"unexpected {code} on renumber")
        _leave_to_menu(st)
    if error:
        raise error
    return get_item(new_number)
