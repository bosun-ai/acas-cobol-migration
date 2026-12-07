"""Store faults on a port, file for file as the legacy driver's (bench/acas_sales/driver/faults.py): the store of a
legacy data file is the SQLite file of the same name with `.db` for `.dat` (`salesled.dat` -> `salesled.db`).

store_missing moves the store file aside; store_readonly gives it to root and takes away its write permission, so the
port (running as nobody) can neither write it nor give the permission back; store_restore undoes both. What is set
aside, and the owners and modes taken away, wait in WORKSPACE/faults, outside the data directory. The answers are
the legacy driver's.
"""
from __future__ import annotations

import json
import os
import shutil
import stat

DATA = "/var/tmp/acas-data"
WRITE = stat.S_IWUSR | stat.S_IWGRP | stat.S_IWOTH


def use_data(directory: str):
    global DATA
    DATA = directory


def store_of(legacy_file) -> str:
    """The port's store file for a legacy data file name."""
    if not isinstance(legacy_file, str) or not legacy_file or "/" in legacy_file or legacy_file.startswith("."):
        raise ValueError("file takes the name of a file in the data directory")
    return legacy_file.rsplit(".", 1)[0] + ".db"


def _aside() -> str:
    return os.path.join(os.path.dirname(DATA), "faults")


def _modes_file() -> str:
    return os.path.join(_aside(), "modes.json")


def _modes() -> dict:
    return json.load(open(_modes_file())) if os.path.exists(_modes_file()) else {}


def store_missing(given: dict) -> dict:
    path = os.path.join(DATA, store_of(given.get("file")))
    existed = os.path.exists(path)
    if existed:
        os.makedirs(_aside(), exist_ok=True)
        shutil.move(path, os.path.join(_aside(), os.path.basename(path)))
    return {"file": given["file"], "existed": existed}


def store_readonly(given: dict) -> dict:
    path = os.path.join(DATA, store_of(given.get("file")))
    existed = os.path.exists(path)
    if existed:
        os.makedirs(_aside(), exist_ok=True)
        modes = _modes()
        status = os.stat(path)
        modes.setdefault(os.path.basename(path), [stat.S_IMODE(status.st_mode), status.st_uid, status.st_gid])
        with open(_modes_file(), "w") as f:
            json.dump(modes, f)
        os.chown(path, 0, 0)
        os.chmod(path, status.st_mode & ~WRITE)
    return {"file": given["file"], "existed": existed}


def store_restore(given: dict) -> dict:
    """Every store set aside goes back and every store made read-only gets its owner and mode back. The answer names
    the legacy data files, as the legacy driver's does."""
    aside = _aside()
    if not os.path.isdir(aside):
        return {"restored": []}
    modes = _modes()
    if modes:
        os.remove(_modes_file())
    moved = sorted(os.listdir(aside))
    for name in moved:
        shutil.move(os.path.join(aside, name), os.path.join(DATA, name))
    for name, (mode, uid, gid) in modes.items():
        path = os.path.join(DATA, name)
        if os.path.exists(path):
            os.chown(path, uid, gid)
            os.chmod(path, mode)
    os.rmdir(aside)
    return {"restored": sorted({name.rsplit(".", 1)[0] + ".dat" for name in set(moved) | set(modes)})}
