"""What a screen field can physically take, as the keys that fill it in full. These are the driver's only checks
before the screens (README, "Driver-only checks"); anything a field can hold is typed and left to ACAS."""
from __future__ import annotations

import re

PRINTABLE = re.compile(r"[\x20-\x7e]*")


def text(value, name: str, width: int) -> str:
    """Printable text, padded to the field so it overwrites what the field showed."""
    value = "" if value is None else value
    if not isinstance(value, str) or len(value) > width or not PRINTABLE.fullmatch(value):
        raise ValueError(f"{name} takes printable text of at most {width} characters")
    return value.ljust(width)


def digits(value, name: str, width: int) -> str:
    """A whole number, zero-filled to the field."""
    if isinstance(value, bool) or not isinstance(value, int) or not 0 <= value < 10 ** width:
        raise ValueError(f"{name} takes a whole number of at most {width} digits")
    return str(value).rjust(width, "0")


def money(value, name: str, whole: int) -> str:
    """An amount with two places, typed in full ("0000012.50" for 7 whole digits)."""
    m = re.fullmatch(r"(\d{1,%d})(?:\.(\d{1,2}))?" % whole, value if isinstance(value, str) else "")
    if not m:
        raise ValueError(f"{name} takes an amount such as \"12.50\" ({whole} digits, two places)")
    return m.group(1).rjust(whole, "0") + "." + (m.group(2) or "").ljust(2, "0")


def rate(value, name: str) -> str:
    """A percentage field (99.99)."""
    return money(value, name, 2)


def uk_date(value, name: str) -> str:
    """An ISO date as typed into a dd/mm/yyyy field; whether it is a calendar date is ACAS's to say."""
    if not isinstance(value, str) or not re.fullmatch(r"\d{4}-\d\d-\d\d", value):
        raise ValueError(f"{name} takes a date YYYY-MM-DD")
    return f"{value[8:10]}/{value[5:7]}/{value[0:4]}"
