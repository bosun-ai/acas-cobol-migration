"""The operator's terminal: an ACAS program on a pty (screen.Session) that also keeps every ACAS message it showed.

ACAS shows messages two ways: through maps99 on line 23 or 24, from the message file ("W-003 !!Customer Record Not
Found!!"), and as literals of the program ("SL109 <<<Can not Delete currently active account>>>", "ST113 ..."). It
often paints one over another before the operator could read the first (W-018 is replaced by S-015 "Press Return To
Continue" in the same instant). The terminal notes each message the moment it is complete on screen, checked against
the message file and the programs' literals, so a step can report what ACAS said, in order, verbatim.

A program's stderr goes to /dev/null, not to the terminal: the runtime's libxml2 is older than the one libcob was
built against (Debian's 2.12.7+really2.9.14), so libxml2's version check writes "Warning: program compiled against
libxml 212 using older 209" to stderr as every program starts, racing the screen's first paint, which made the
screens Parity captures differ from run to run. ACAS draws its screens on stdout (curses); nothing an operation
answers comes from stderr.

Programs start with CAP_DAC_OVERRIDE and CAP_DAC_READ_SEARCH out of their bounding set: the driver runs as root, and
without the drop a read-only data file (a fault the proofs inject) would still be writable.
"""
from __future__ import annotations

import ctypes
import glob
import os

import pexpect

from messages import file_statuses, maps99_messages, messages_in, program_literals
from screen import COLS, ROWS, Session, _Screen, _Stream

PR_CAPBSET_DROP, CAP_DAC_OVERRIDE, CAP_DAC_READ_SEARCH = 24, 1, 2
_libc = ctypes.CDLL(None, use_errno=True)


def _obey_file_modes():
    """In the forked child, before exec (its pty already its stdin, stdout and stderr): root keeps no capability to
    override file permissions, and stderr goes to /dev/null rather than onto the screen."""
    for capability in (CAP_DAC_OVERRIDE, CAP_DAC_READ_SEARCH):
        if _libc.prctl(PR_CAPBSET_DROP, capability, 0, 0, 0) != 0:
            raise OSError(ctypes.get_errno(), "prctl(PR_CAPBSET_DROP)")
    devnull = os.open(os.devnull, os.O_WRONLY)
    os.dup2(devnull, 2)
    os.close(devnull)
MESSAGE_FILE = "/opt/legacy/lib/error.txt"
FILE_STATUS_MEANINGS = "/opt/legacy/src/copybooks/FileStat-Msgs.cpy"


class _NotingScreen(_Screen):
    """Notes the messages on screen before anything is drawn over them."""

    def __init__(self, cols, rows, note):
        super().__init__(cols, rows)
        self._note = note
        self.size_errors = 0

    def draw(self, data):
        self._note(self)
        if "SizEr" in data:                  # sl910/sl920's size error, painted over at once by the quantity
            self.size_errors += 1
        super().draw(data)

    # A message can be painted and wiped within one read of the pty: note the screen before anything is wiped too.
    def erase_in_line(self, *args, **kwargs):
        self._note(self)
        super().erase_in_line(*args, **kwargs)

    def erase_in_display(self, *args, **kwargs):
        self._note(self)
        super().erase_in_display(*args, **kwargs)


class Terminal(Session):
    known: dict[str, str] | None = None
    statuses: dict[str, str] | None = None
    latest: "Terminal | None" = None

    def __init__(self, program: str, cwd: str, env: dict[str, str]):   # its own pty set-up, not Session.__init__
        if Terminal.known is None:
            Terminal.known = maps99_messages(MESSAGE_FILE) | program_literals(
                sorted(glob.glob("/opt/legacy/src/sales/*.cbl") + glob.glob("/opt/legacy/src/stock/*.cbl")))
            Terminal.statuses = file_statuses(FILE_STATUS_MEANINGS)
        self.shown: list[str] = []
        self._showing: dict[int, list[str]] = {}
        self.screen = _NotingScreen(COLS, ROWS, self._note)
        self.stream = _Stream(self.screen)
        self.child = pexpect.spawn(program, [], cwd=cwd, env=env, dimensions=(ROWS, COLS),
                                   preexec_fn=_obey_file_modes)
        self.log: list[str] = []
        self.received = 0
        self.killed_by: int | None = None
        Terminal.latest = self

    def messages(self, line: str) -> list[str]:
        """The complete messages a screen line shows, each with the file status shown after it."""
        return messages_in(line, self.known, self.statuses) if "-" in line or "S" in line else []

    def _note(self, screen):
        for row, line in enumerate(screen.display):
            now, before = self.messages(line), self._showing.get(row, [])
            for message in now:
                if message in before:
                    continue
                # The same message, its file status painted after it since the last note: one message, not two.
                grown = next((m for m in before if message.startswith(m) and m in self.shown), None)
                if grown is None:
                    self.shown.append(message)
                else:
                    self.shown[len(self.shown) - 1 - self.shown[::-1].index(grown)] = message
            self._showing[row] = now

    def _pump(self, timeout: float) -> bool:
        fed = super()._pump(timeout)
        if fed:
            self._note(self.screen)
        return fed

    def close(self):
        """Close the terminal, noting first whether the program had already ended by a signal (a crash or a kill
        from outside), as against the driver closing it."""
        if self.killed_by is None and not self.child.isalive():
            self.killed_by = self.child.signalstatus
        elif self.child.isalive():
            # The operator closes the terminal: the program stops before its pty goes, so it never writes to a
            # terminal that is gone (a failed write would leave the audit's screen unknown).
            self.child.kill(9)
            self.child.wait()
        super().close()

    def since(self, mark: int) -> list[str]:
        """The messages shown since len(self.shown) was `mark`."""
        return self.shown[mark:]
