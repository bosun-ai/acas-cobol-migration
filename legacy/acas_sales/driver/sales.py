"""Operators at the ACAS Sales Ledger: the `sales` menu program on a terminal, entered with the business date.

ACAS opens its parameter file (system.dat) for I-O when a menu program starts and keeps it, locked, until the
operator leaves with X; only then is the system record (next invoice number, batch counters, ...) written back. A
second operator cannot start any ACAS menu meanwhile: the program says "Problem with opening system file. Hit return
to clear" and stops. So by default each step is one visit (start, operate, X); a step given `"stay": true` leaves
its operator at the menu, holding the system file, until that operator's next step (or the end of the case).
"""
from __future__ import annotations

import os
import re
from datetime import date, timedelta

import acas
from messages import Refused, refusal
from screen import CR, ScreenError, program_env
from terminal import Terminal

ESC = "\x1b"
MENU_TITLE = "Sales Ledger System Menu"
MENU_REPLY = (6, 44)
SYSTEM_FILE_IN_USE = "Problem with opening system file. Hit return to clear"


def message_lines(t: Terminal, *rows: int) -> list[str]:
    """What screen rows show, without the empty ones: a row's messages as the terminal notes them (with their file
    status), or else the row trimmed."""
    return [line for r in rows for line in (t.messages(t.row(r)) or [t.row(r).strip()]) if line]


# ------------------------------------------------------------------------------------------------
# The case's data and the business date
# ------------------------------------------------------------------------------------------------
class Case:
    data = os.environ.get("ACAS_LEDGERS", "/opt/legacy/data")
    work = "/tmp/acas-sales-driver"

    @classmethod
    def spool(cls) -> str:
        return cls.work + "/spool"


def use_data(directory: str):
    """Point the screens, the stock operations and the exporter at one case's data, with scratch of our own."""
    os.environ["ACAS_LEDGERS"] = directory
    Case.data = acas.DATA = directory
    Case.work = acas.WORK = "/tmp/acas-sales-driver/%d" % os.getpid()
    acas.SPOOL = Case.spool()
    acas.Session = Terminal                 # the stock operations run on the same kind of terminal
    os.makedirs(Case.spool(), exist_ok=True)


# The system record (system.dat, relative, slot 1: copybooks/wssystem.cob) holds the business date as Run-Date, a
# binary-long day number (COBOL's INTEGER-OF-DATE: 1 is 1601-01-01) at byte 27 of the file, in the machine's order.
RUN_DATE_AT = 27
DAY_ONE = date(1601, 1, 1)


def business_day() -> date | None:
    """The business date in the system record, read from system.dat itself (not through the exporter, which needs
    the stock file too); None when there is no system record to read (the program will then start its set-up)."""
    try:
        with open(os.path.join(Case.data, "system.dat"), "rb") as f:
            raw = f.read(RUN_DATE_AT + 4)
    except OSError:
        return None
    if len(raw) < RUN_DATE_AT + 4:
        return None
    day = int.from_bytes(raw[RUN_DATE_AT:RUN_DATE_AT + 4], "little", signed=True)
    return DAY_ONE + timedelta(days=day - 1) if day > 0 else None


def uk_date(d: date) -> str:
    return d.strftime("%d/%m/%Y")


def iso_from_uk(text: str) -> str | None:
    t = text.strip()
    if not re.match(r"^\d\d/\d\d/\d{4}$", t):
        return None
    return f"{t[6:10]}-{t[3:5]}-{t[0:2]}"


def spooled() -> list[str]:
    """Names of the print jobs in the spool, oldest first."""
    return sorted(os.listdir(Case.spool()))


def print_job(name: str) -> list[str]:
    with open(os.path.join(Case.spool(), name), "rb") as f:
        raw = f.read().decode("latin-1")
    return raw.replace("\f", "\n").replace("\r", "").split("\n")


# ------------------------------------------------------------------------------------------------
# Starting a menu program
# ------------------------------------------------------------------------------------------------
SET_UP = ("S y s t e m   S e t - U p", "Enter the Company Name", "ACAS System Setup Routine")


def start_refused(t: Terminal, ready_text: str, locked_code: str) -> Refused | None:
    """None when the program reached Start of Day (`ready_text`); otherwise the refusal, the program closed.

    Locked out (another operator holds the system file), the program says so, waits for Return and stops; its
    attempt has already emptied system.dat (it opens the file for output to start a new set-up, which truncates it
    before the lock refuses the open). Without a usable system record it starts the System Set-Up instead; the
    operator does not go through it and closes the terminal."""
    state = t.wait(lambda s: "ready" if s.shows(ready_text) else
                   "locked" if s.shows(SYSTEM_FILE_IN_USE) else
                   "set-up" if any(s.shows(x) for x in SET_UP) else
                   "stopped" if not s.child.isalive() else
                   "prompt" if s.cursor[0] == 24 and s.received > 0 else None, "Start of Day")
    if state == "ready":
        return None
    try:
        if state == "locked":
            shown = t.shown or [line for line in message_lines(t, *range(2, 25)) if SYSTEM_FILE_IN_USE in line]
            t.send(CR)
            t.wait(lambda s: not s.child.isalive(), "the program to stop")
            return refusal(shown, locked_code)
        if state == "set-up":
            return Refused("SYSTEM_SET_UP", t.row(1).strip())
        if state == "prompt":                 # an error it waits on before Start of Day (an empty system file)
            shown = t.shown or message_lines(t, 23, 24)
            t.send(CR)
            return refusal(shown, "STOPPED")
        return refusal(t.shown or message_lines(t, *range(1, 25)), "STOPPED")
    finally:
        t.close()


# ------------------------------------------------------------------------------------------------
# Operators
# ------------------------------------------------------------------------------------------------
class Operator:
    """One terminal. It is either idle or at the Sales Ledger menu."""

    def __init__(self, name: str):
        self.name = name
        self.term: Terminal | None = None

    @property
    def at_menu(self) -> bool:
        return self.term is not None

    def sales(self) -> Terminal:
        """The terminal at the Sales Ledger menu, starting `sales` with the business date when idle."""
        if self.term is None:
            self.term = self._start()
        return self.term

    def _start(self) -> Terminal:
        env = dict(program_env(), ACAS_LEDGERS=Case.data, ACAS_IRS=Case.data + "/irs", ACAS_SPOOL=Case.spool())
        day = business_day()       # read before the program opens (and may empty) the system file
        t = Terminal("/opt/legacy/bin/sales", Case.data, env)
        refused = start_refused(t, "Enter todays date", "SYSTEM_FILE_IN_USE")
        if refused:
            raise refused
        t.wait(lambda s: s.cursor == (8, 47), "the date field")
        t.send(uk_date(day) + CR)
        self.menu(t)
        return t

    @staticmethod
    def menu(t: Terminal):
        t.wait(lambda s: s.shows(MENU_TITLE) and s.cursor == MENU_REPLY, "the Sales Ledger menu")

    def leave(self):
        """X at the menu: ACAS writes the system record and stops."""
        t, self.term = self.term, None
        if t is None:
            return
        try:
            self.menu(t)
            t.send("X")
            t.wait(lambda s: s.shows("press a key"), "the end of the program")
            t.send(CR)
            t.wait(lambda s: not s.child.isalive(), "sales to stop")
        finally:
            t.close()

    def abandon(self):
        """After a failed step: the terminal is closed without X (the system record is not written)."""
        if self.term is not None:
            self.term.close()
            self.term = None


OPERATORS = {"a": Operator("a"), "b": Operator("b")}


def leave_all():
    for operator in OPERATORS.values():
        operator.leave()


def operator(name: str) -> Operator:
    if name not in OPERATORS:
        raise ValueError(f"session must be one of {sorted(OPERATORS)}")
    return OPERATORS[name]


def choose(t: Terminal, key: str, ready, what: str):
    """At the menu, pick a letter and wait for the screen it opens."""
    Operator.menu(t)
    t.send(key)
    return t.wait(ready, what)


PRESS_RETURN = (24, 79)
SLOW = 0.6       # seconds a screen must stay as it is before "nothing happened" counts


def settled_outcome(t: Terminal, keys: str, outcomes: dict, what: str, quiet: tuple[str, ...] = ()):
    """Send keys, then wait for the first of the named screen states to hold once the program has reacted. An
    outcome named in `quiet` (the program said nothing) only counts when the screen stays so for SLOW seconds."""
    mark = t.received
    t.send(keys)

    def state(s):
        if s.received == mark:
            return None
        for name, holds in outcomes.items():
            if holds(s):
                return name
        return None
    while True:
        outcome = t.wait(state, what)
        if outcome not in quiet:
            return outcome
        seen = t.received
        t._pump(SLOW)
        if t.received == seen and state(t) == outcome:
            return outcome


def press_return_until(t: Terminal, done, what: str, tries: int = 4):
    """Answer "Press Return" prompts (ACAS sometimes asks twice in a row) until `done` holds."""
    for _ in range(tries):
        t.send(CR)
        outcome = t.wait(lambda s: "done" if done(s) else "again" if s.cursor == PRESS_RETURN else None, what)
        if outcome == "done":
            return
    raise ScreenError(f"still asked to press Return waiting for {what}:\n{t.dump()}")


__all__ = ["CR", "ESC", "Case", "OPERATORS", "Operator", "Refused", "ScreenError", "Terminal", "business_day",
           "choose", "iso_from_uk", "leave_all", "message_lines", "operator", "press_return_until", "print_job",
           "refusal", "settled_outcome", "spooled", "uk_date", "use_data"]
