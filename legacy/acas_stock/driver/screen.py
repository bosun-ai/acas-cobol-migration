"""One ACAS `stock` session on a pty, rendered by pyte into the 80x24 screen a user would see.

Every wait is on screen state: text on a row, the cursor at a field, or both, with the output
quiet for a moment so the repaint has landed. A wait that times out raises ScreenError with the
whole screen, so a failure shows what the program was showing.
"""
from __future__ import annotations

import os
import time

import pexpect
import pyte

ROWS, COLS = 24, 80
TAB, CR = "\t", "\r"
QUIET = 0.04          # seconds without output before a screen counts as settled
TIMEOUT = 20.0


class ScreenError(RuntimeError):
    pass


class _Screen(pyte.Screen):
    """pyte screen that also understands REP (CSI n b), used by ncurses under TERM=xterm."""

    _last = " "

    def draw(self, data):
        if data:
            self._last = data[-1]
        super().draw(data)

    def repeat_last(self, count=1, *_args, **_kwargs):
        super().draw(self._last * max(count, 1))


class _Stream(pyte.ByteStream):
    csi = {**pyte.ByteStream.csi, "b": "repeat_last"}


class Session:
    def __init__(self, program: str, cwd: str, env: dict[str, str]):
        self.screen = _Screen(COLS, ROWS)
        self.stream = _Stream(self.screen)
        self.child = pexpect.spawn(program, [], cwd=cwd, env=env, dimensions=(ROWS, COLS))
        self.log: list[str] = []
        self.received = 0

    # --- reading -------------------------------------------------------------------------
    def _pump(self, timeout: float) -> bool:
        try:
            data = self.child.read_nonblocking(65536, timeout)
            self.received += len(data)
            self.stream.feed(data)
            return True
        except pexpect.TIMEOUT:
            return False
        except pexpect.EOF:
            return False

    def row(self, n: int) -> str:
        """Screen row n (1-based), right-trimmed."""
        return self.screen.display[n - 1].rstrip()

    def text(self) -> str:
        return "\n".join(f"{i:2}|{line.rstrip()}" for i, line in enumerate(self.screen.display, 1))

    @property
    def cursor(self) -> tuple[int, int]:
        return self.screen.cursor.y + 1, self.screen.cursor.x + 1

    def dump(self) -> str:
        return f"cursor={self.cursor}\n{self.text()}"

    def wait(self, condition, what: str, timeout: float = TIMEOUT):
        """Wait until condition(self) holds on a settled screen; returns the condition's value."""
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if self._pump(QUIET):
                continue
            value = condition(self)
            if value:
                return value
            if not self.child.isalive() and not self._pump(0):
                break
            self._pump(0.02)
        raise ScreenError(f"timed out waiting for {what}; screen:\n{self.dump()}\nkeys: {self.log[-12:]}")

    def at(self, row: int, col: int, what: str = "", timeout: float = TIMEOUT):
        return self.wait(lambda s: s.cursor == (row, col), what or f"cursor at {row},{col}", timeout)

    def shows(self, needle: str, row: int | None = None) -> bool:
        if row is not None:
            return needle in self.row(row)
        return any(needle in line for line in self.screen.display)

    # --- writing -------------------------------------------------------------------------
    def send(self, keys: str):
        self.log.append(keys)
        self.child.send(keys)

    def field(self, row: int, col: int, value: str, end: str = CR, what: str = ""):
        """Wait for the cursor at a field, then type its full contents and the key that ends it."""
        self.at(row, col, what)
        self.send(value + end)

    def close(self):
        try:
            self.child.close(force=True)
        except Exception:
            pass


def program_env() -> dict[str, str]:
    data = os.environ.get("ACAS_LEDGERS", "/opt/legacy/data")
    env = {k: v for k, v in os.environ.items() if not k.startswith("COB_")}
    env.update(ACAS_LEDGERS=data, ACAS_IRS=data + "/irs", ACAS_BIN="/opt/legacy/bin",
               COB_LIBRARY_PATH="/opt/legacy/lib", TERM="xterm", ESCDELAY="25",
               PATH="/opt/legacy/bin:" + env.get("PATH", "/usr/bin:/bin"))
    return env
