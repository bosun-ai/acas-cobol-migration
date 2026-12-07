"""Store faults the proofs inject, the same for any subject: they act on the case workspace's data directory only.

store_missing moves a data file aside, store_readonly takes away its write permission, store_restore undoes both.
The files set aside, and the modes taken away, wait in WORKSPACE/faults, outside the data directory.
"""
from __future__ import annotations

import json
import os
import shutil
import stat

from sales import Case


def _path(given: dict) -> str:
    name = given.get("file")
    if not isinstance(name, str) or not name or "/" in name or name.startswith("."):
        raise ValueError("file takes the name of a file in the data directory")
    return os.path.join(Case.data, name)


def _aside() -> str:
    return os.path.join(os.path.dirname(Case.data), "faults")


def store_missing(given: dict) -> dict:
    path = _path(given)
    existed = os.path.exists(path)
    if existed:
        os.makedirs(_aside(), exist_ok=True)
        shutil.move(path, os.path.join(_aside(), os.path.basename(path)))
    return {"file": os.path.basename(path), "existed": existed}


WRITE = stat.S_IWUSR | stat.S_IWGRP | stat.S_IWOTH


def _modes_file() -> str:
    return os.path.join(_aside(), "modes.json")


def store_readonly(given: dict) -> dict:
    path = _path(given)
    existed = os.path.exists(path)
    if existed:
        os.makedirs(_aside(), exist_ok=True)
        modes = json.load(open(_modes_file())) if os.path.exists(_modes_file()) else {}
        mode = os.stat(path).st_mode
        modes.setdefault(os.path.basename(path), stat.S_IMODE(mode))
        with open(_modes_file(), "w") as f:
            json.dump(modes, f)
        os.chmod(path, mode & ~WRITE)
    return {"file": os.path.basename(path), "existed": existed}


def store_restore(given: dict) -> dict:
    """Every file set aside goes back (replacing what the legacy created in its place) and every file made read-only
    gets its mode back."""
    aside = _aside()
    if not os.path.isdir(aside):
        return {"restored": []}
    modes = json.load(open(_modes_file())) if os.path.exists(_modes_file()) else {}
    if modes:
        os.remove(_modes_file())
    restored = sorted(os.listdir(aside))
    for name in restored:
        shutil.move(os.path.join(aside, name), os.path.join(Case.data, name))
    for name, mode in modes.items():
        if os.path.exists(os.path.join(Case.data, name)):
            os.chmod(os.path.join(Case.data, name), mode)
    os.rmdir(aside)
    return {"restored": sorted(set(restored) | set(modes))}
