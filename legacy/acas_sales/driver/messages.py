"""What ACAS says: its message file, the programs' coded literals, finding them on a screen line, and a refusal
made of them. Pure text; the terminal (terminal.py) and the operations use it."""
from __future__ import annotations

import re

CODE = re.compile(r"(?<![A-Z0-9-])(?:[A-Z]-(\d{3})|(S[LT]\d{3})) ")
LITERAL = re.compile(r'value\s+"((S[LT]\d{3}) [^"]*)"')


def maps99_messages(path: str) -> dict[str, str]:
    """The message file as {"003": "!!Customer Record Not Found!!"}: each line is NNN, severity, response, screen
    line, text."""
    with open(path, encoding="latin-1") as f:
        return {line[:3]: line[7:].rstrip("\r\n").strip() for line in f if len(line) > 7}


def program_literals(sources: list[str]) -> dict[str, str]:
    """The programs' coded message literals as {"SL109": "<<<Can not Delete currently active account>>>"}."""
    literals = {}
    for path in sources:
        with open(path, encoding="latin-1") as f:
            for line in f:
                m = LITERAL.search(line)
                if m and not line.lstrip().startswith("*>") and not m.group(1)[6:].startswith("("):  # not a name
                    literals.setdefault(m.group(2), m.group(1)[6:].strip())
    return literals


STATUS_MEANING = re.compile(r"WHEN (\d\d) MOVE '([^']*)'")
# A file status the program shows on the message's line, a few columns after it: two digits, then perhaps the
# status's meaning (FileStat-Msgs.cpy), then nothing or a wider gap.
FILE_STATUS = re.compile(r"^( {1,3}(\d\d))( {1,3}[^ ].*?)?(?= {2,}|$)")


def file_statuses(path: str) -> dict[str, str]:
    """The legacy's file status meanings (its FileStat-Msgs.cpy) as {"48": "Output Denied"}."""
    with open(path, encoding="latin-1") as f:
        return {m.group(1): m.group(2).strip() for m in STATUS_MEANING.finditer(f.read())}


def messages_in(line: str, known: dict[str, str], statuses: dict[str, str] | None = None) -> list[str]:
    """The complete messages a screen line shows (other text may surround them), each with the file status the
    program shows after it on that line, verbatim: `SL135 Error On Re/write Sales File  35 File Not Found`."""
    found = []
    for m in CODE.finditer(line):
        text = known.get(m.group(1) or m.group(2), "")
        if text and line[m.end():].startswith(text):
            message = m.group(0) + text
            status = FILE_STATUS.match(line[m.end() + len(text):]) if statuses is not None else None
            if status:
                meaning = (status.group(3) or "").strip()
                message += status.group(1) + (status.group(3) if meaning == statuses.get(status.group(2)) else "")
            found.append(message)
    return found


MESSAGE_CODE = re.compile(r"\b([A-Z]-\d{3}|S[LT]\d{3})\b")


class Refused(Exception):
    """The legacy refused the operation: its message (verbatim, trimmed) and the code it carries, or for a message
    without a code (or a refusal without a message) the driver's name for the situation."""

    def __init__(self, code: str, message: str):
        super().__init__(f"{code}: {message}")
        self.code, self.message = code, message


def refusal(messages: list[str], fallback_code: str) -> Refused:
    """A refusal from the messages a step saw, in order: the code is the first message's own code."""
    text = " / ".join(m for m in messages if m)
    m = MESSAGE_CODE.search(text)
    return Refused(m.group(1) if m else fallback_code, text)
