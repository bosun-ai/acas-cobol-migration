"""Opening and leaving the ACAS ledger menus (sales, general) on a pty.

Each menu program starts with Start of Day (the business date), shows its letter menu, and on X
writes its system record and waits for a key.
"""
from __future__ import annotations

import pexpect

from screen import CR, Session, program_env

MENU_TITLES = {"sales": "Sales Ledger System Menu", "general": "General Ledger System Menu"}


def data_env(data: str) -> dict[str, str]:
    return dict(program_env(), ACAS_LEDGERS=data, ACAS_IRS=data + "/irs")


def start(program: str, data: str) -> Session:
    return Session(f"/opt/legacy/bin/{program}", data, data_env(data))


def open_menu(program: str, data: str, date: str) -> Session:
    s = start(program, data)
    s.wait(lambda s: s.shows("Enter todays date"), "Start Of Day")
    s.send(date + CR)
    s.wait(lambda s: s.shows(MENU_TITLES[program]) and s.cursor == (6, 44), f"the {program} menu")
    return s


def choose(s: Session, key: str, title: str, timeout: float = 20):
    """Pick a menu letter (or number) and wait for the screen it opens."""
    s.send(key)
    s.wait(lambda s: s.shows(title), title, timeout)


def back_to_menu(s: Session, program: str):
    s.wait(lambda s: s.shows(MENU_TITLES[program]) and s.cursor == (6, 44), f"the {program} menu")


def leave(s: Session):
    s.send("X")
    s.wait(lambda s: s.shows("press a key"), "end of program")
    s.send(CR)
    s.child.expect(pexpect.EOF, timeout=20)
    s.close()
