"""The port's stores: one SQLite file per legacy data file, one table per record layout, one column per elementary
item of that layout as Parity's views decode it (layouts.json).

  store.py schema                     every store file's tables, as SQL
  store.py seed REPORT OUT            the seed records Parity decoded (a `parity verify --report` of extract/) as JSON
  store.py load SEED_JSON DIR         create DIR/<file>.db for every store, holding the seed records
  store.py maps                       the Parityfile's @stores blocks: Parity row maps, file to table

A column is the item's name (fillers left out, the named items of a filler group kept); an item that OCCURS
n times is n columns, `<name>__01` to `<name>__n` (for a group, each of its items so numbered). Values are what
Parity decodes: text without trailing spaces, whole numbers as integers, numbers with decimal places as exact text
("26.06", "-3.90", "0.7831"). This is what Parity's row maps (`fields by name`) compare.
"""
from __future__ import annotations

import json
import os
import sqlite3
import sys
from dataclasses import dataclass

HERE = os.path.dirname(os.path.abspath(__file__))
LAYOUTS = os.path.join(HERE, "layouts.json")


@dataclass(frozen=True)
class Column:
    name: str
    path: tuple  # item names and occurrence indexes from the record's top
    kind: str    # "text", "integer" or "decimal"
    width: int = 0  # a text item's width in characters

    @property
    def sql_type(self) -> str:
        return "INTEGER" if self.kind == "integer" else "TEXT"


def kind(picture: str) -> str:
    if picture.startswith("x("):
        return "text"
    return "decimal" if "v" in picture else "integer"


def columns(fields: list[dict], path: tuple = (), suffix: str = "") -> list[Column]:
    found = []
    for item in fields:
        times = item.get("occurs")
        for n in range(times or 1):
            here = path + ((item["name"], n) if times else (item["name"],))
            name_suffix = f"{suffix}__{n + 1:02d}" if times else suffix
            if "fields" in item:   # a group's items, a filler group's too
                found += columns(item["fields"], here, name_suffix)
            elif not item["name"].startswith("filler"):
                width = item["size"] if kind(item["type"]) == "text" else 0
                found.append(Column(item["name"] + name_suffix, here, kind(item["type"]), width))
    names = [c.name for c in found]
    if not path and len(set(names)) != len(names):
        raise ValueError(f"duplicate columns in a layout: {sorted({n for n in names if names.count(n) > 1})}")
    return found


@dataclass(frozen=True)
class Table:
    name: str
    file: str       # the legacy data file
    view: str       # the Parity view that decodes it
    columns: list
    key: list       # the columns that identify a row
    when: str | None  # for a file of several layouts: the item a record of this layout has
    slots: list | None
    leave_out: tuple = ()  # items of the layout a record does not hold (cut by a short record)

    @property
    def store(self) -> str:
        return self.file.rsplit(".", 1)[0] + ".db"

    def holds(self, record: dict) -> bool:
        """Whether a decoded record is one of this table's rows: it has the `with` item (at any depth) and the slot."""
        return ((self.when is None or self.when in _items(record))
                and (self.slots is None or record.get("slot") in self.slots))

    def row(self, record: dict) -> dict:
        """A decoded legacy record as this table's row."""
        row = {k: record[k] for k in self.key if k in ("slot", "ordinal")}
        for column in self.columns:
            value = record
            for step in column.path:
                value = value[step]
            row[column.name] = value.rstrip() if column.kind == "text" else value
        return row

    def all_columns(self) -> list[tuple[str, str]]:
        position = [(k, "INTEGER") for k in self.key if k in ("slot", "ordinal")]
        return position + [(c.name, c.sql_type) for c in self.columns]

    def create(self) -> str:
        cols = ", ".join(f"{name} {sql_type} NOT NULL" for name, sql_type in self.all_columns())
        return f"CREATE TABLE {self.name} ({cols}, PRIMARY KEY ({', '.join(self.key)}));"


def _items(record) -> set:
    """Every item name of a decoded record, at any depth."""
    if isinstance(record, dict):
        return set(record) | {name for value in record.values() for name in _items(value)}
    if isinstance(record, list):
        return {name for value in record for name in _items(value)}
    return set()


def tables(layouts: dict | None = None) -> list[Table]:
    if layouts is None:
        with open(LAYOUTS) as f:
            layouts = json.load(f)
    return [Table(name, file, entry["view"], columns(t["fields"]), t["key"], t.get("when"), t.get("slots"),
                  tuple(t.get("except", ())))
            for file, entry in layouts.items() for name, t in entry["tables"].items()]


def schema(all_tables: list[Table]) -> str:
    out = []
    for store in sorted({t.store for t in all_tables}):
        out.append(f"-- {store}")
        out += [t.create() for t in all_tables if t.store == store]
    return "\n".join(out) + "\n"


# ---------------------------------------------------------------------------------------------
# The seed: the legacy's seed data files as Parity decoded them
# ---------------------------------------------------------------------------------------------
def seed_records(report: dict) -> dict[str, list[dict]]:
    """The records of every data file restored by the extraction proof's last step, by file name."""
    records = {}   # purchled.dat, openitm3.dat and invoice.dat decode by the layouts Parityfile.port chooses
    for case in report["cases"]:
        views = case["legacy"]["evidence"]["views"]
        for view in ("berkeley_db_state", "cobol_record_file_state"):
            for change in views.get(view, {}).get("added", []):
                prefix = "parity://workspace/data/"
                if change["resource"].startswith(prefix) and change.get("step") == "back" and change.get("after"):
                    records[change["resource"][len(prefix):]] = change["after"].get("records") or []
    return dict(sorted(records.items()))


def load(seed: dict[str, list[dict]], directory: str, all_tables: list[Table]):
    os.makedirs(directory, exist_ok=True)
    for store in sorted({t.store for t in all_tables}):
        db = sqlite3.connect(os.path.join(directory, store))
        for table in (t for t in all_tables if t.store == store):
            db.execute(table.create())
            for record in seed.get(table.file, []):
                if table.holds(record):
                    row = table.row(record)
                    db.execute(f"INSERT INTO {table.name} ({', '.join(row)}) VALUES ({', '.join('?' * len(row))})",
                               list(row.values()))
        db.commit()
        db.close()


# ---------------------------------------------------------------------------------------------
# The Parity maps: each legacy data file against its store file, at every step
# ---------------------------------------------------------------------------------------------
def row_map(table: Table) -> str:
    """Parity's row map of one table: the legacy file's records of its layout against its rows, item by column."""
    options = []
    if table.key not in (["slot"], ["ordinal"]):
        options.append(f"key [{', '.join(table.key)}]")
    if table.when:
        options.append(f"with {table.when}")
    if table.leave_out:
        options.append(f"except [{', '.join(table.leave_out)}]")
    if table.slots:
        options.append(f"only slot [{', '.join(map(str, table.slots))}]")
    lines = "".join(f"\n    {o}" for o in options)
    return (f"  map {table.name} {{\n    legacy views.{table.view} file \"{table.file}\"\n"
            f"    target views.sqlite_state table \"{table.name}\"\n    fields by name{lines}\n"
            f"  }} because \"the port keeps {table.file} as the rows of {table.store}, one column per item\"\n")


def blocks(all_tables: list[Table]) -> str:
    """The Parityfile's blocks: @stores, a row map of every table, for every proof; @stores_but_system for a proof
    that maps system.dat itself (a legacy defect empties it). The print files need no map: Parity reads both
    subjects' `prt-1` alike, as bytes of a sequential file, and compares them."""
    every = "".join(row_map(t) for t in all_tables)
    but_system = "".join(row_map(t) for t in all_tables if t.file != "system.dat")
    return f"@stores = {{\n{every}}}\n\n@stores_but_system = {{\n{but_system}}}\n"


def main(argv: list[str]):
    command = argv[1] if len(argv) > 1 else ""
    if command == "schema":
        print(schema(tables()), end="")
    elif command == "seed" and len(argv) == 4:
        with open(argv[2]) as f:
            records = seed_records(json.load(f))
        with open(argv[3], "w") as f:
            json.dump(records, f, indent=1, sort_keys=True)
    elif command == "load" and len(argv) == 4:
        with open(argv[2]) as f:
            load(json.load(f), argv[3], tables())
    elif command == "maps":
        print(blocks(tables()), end="")
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv)
