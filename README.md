# ACAS Sales and Stock, migrated from COBOL to Rust and SQLite

The Sales Ledger of ACAS 3.01.07 (Applewood Computers Accounting System), with invoicing taken off Stock Control and
the posting of invoices and cash, is a real COBOL accounting system: about 40,000 lines of COBOL in its sales, stock
and copybook directories, running on GnuCOBOL 3.2 with terminal screens over Berkeley DB indexed, relative and
sequential files. Bosun's agent workflow migrated it to a Rust and SQLite application, and Parity checked the
migration against the running original.

> **Reference material, not a product.** This repository is reference material from an evaluation, published to
> show the method and the evidence. The migrated application is not a supported product and is not for production
> use. It comes without any warranty, to the extent permitted by law (see sections 11 and 12 of the GNU General
> Public License version 2 in `LICENSE`). It is not affiliated with or endorsed by ACAS or its author, Vincent Bryan
> Coen.

[![The same invoice entered on ACAS and on the migrated application](media/invoice-entry.png)](media/acas-sales-modernized.mp4)

One flow on both, from invoice to customer balance, then an invoice interrupted half-way: 75 seconds. Click to play.

## Summary

- Twelve migrations of the same application, graded by a hidden suite of 320 cases run on the real ACAS and on each
  migration: Bosun with Parity passed 276.2 of 320 on average (86 %), a coding agent alone (Codex CLI, same model)
  164.0 (51 %). Every one of the six Parity migrations scored above every one of the six by the coding agent alone.
- This application, the best of the twelve: 294 of 320 (92 %).
- The suite compares, through Parity's own capture of both systems, every answer, every stored record after every
  step, the print files byte for byte, the refusal messages on the legacy's screen, crashes at each legacy write and
  two operators at once.
- Cases that left wrong data in the stores: 17.3 per migration with Parity, 85.8 without. This application: 18.
- It prints the same invoice as ACAS, byte for byte (shown in the video).
- It ships with its own proofs (`proofs/`): 48 proofs, 174 cases, passed under audit against the real ACAS in the
  workflow's final check.

## Legacy and migrated, side by side

The legacy is ACAS itself: menu programs on an 80×24 terminal, each screen typed key by key, its data in COBOL
files. The migrated application is a web server with an HTTP/JSON operation for each business action and plain web
pages over them, and keeps each ACAS data file as one SQLite file with a column per COBOL field. Both were worked
with the same business operations:

| Area | What the user does | What both applications do |
|---|---|---|
| Customers | Create, amend, delete, look up; the ledger enquiry | Check-digit customer codes, credit terms, delivery addresses; balance, open items and ageing |
| Invoices | Enter an invoice with stock lines, look one up | Take the stock off, price and total the lines with VAT, late charges and carriage, warn on credit limits, write the stock audit trail |
| Invoice runs | Print, proof and post the invoices | The invoice print file, the proof report, posting to the Sales Ledger with its posting records and open items |
| Cash | Enter payments, proof and post them | Appropriate payments to invoices, deductions and unapplied cash, the payment proof and posting |
| Statements and ageing | Statements, aged debtors | The statement and aged-debtors prints |
| Stock Control | Items, additions, deductions, orders, the audit trail, reports, period end and end of cycle | Average cost, stock value, stock reports, the audit trail and its batches |
| When things go wrong | A data file is missing or read-only, the program is killed half-way, a second operator starts | ACAS's refusal codes and messages; the migrated application leaves its stores all as before or all as after an operation |

Where ACAS itself does worse (for example, a crash between two writes leaves a half-stored invoice), the contract asks
the migrated application for the safe behaviour, and the hidden suite holds each side to its own.

## How we know it behaves the same

Parity runs the same journey twice, once on the real ACAS (through its terminal screens) and once on the migrated
application (through its HTTP operations), and compares what each answered, every record each one stored after every
step (ACAS's files decoded with its own copybook layouts, against the SQLite rows) and the print files byte for byte.
It records everything each side did under audit, so a difference cannot be hidden, and it gives no verdict on
incomplete evidence.

Two sets of journeys were run:

- **The agent's own proofs** (`proofs/`), written while it worked: 48 proofs, 174 cases. They passed on both sides
  in the workflow's final check. `proofs/README.md` walks through one.
- **A hidden suite** of 320 cases in 176 proofs, written and frozen before any migration and never shown to the
  agent. Before any trial it passed an examiner's reference migration (320 of 320), failed an empty one, and caught
  each of 22 deliberately broken versions of the reference. The numbers above come from it.

## Where it still differs

26 of the 320 hidden cases do not pass: 22 differ, and 4 gave no verdict.

- **Some stock entries refused** (4 cases). With some generated dates, and for an order of back-order quantity only,
  the migrated application refuses an item creation, an order or a receipt that ACAS accepts.
- **Supplier checks on an item** (3 cases). ACAS refuses an unknown supplier or a malformed abbreviation with its own
  codes (`ST101 Supplier not found`, `ST103 Abbreviated Stock number Invalid`); the migrated application refuses
  with a generic validation error, and in one case refuses an item ACAS accepts.
- **When the system record is written** (4 cases). ACAS writes back its system record, and sets file-status flags in
  it, at moments the task's contract did not state; the migrated application writes it at others. Migrations of both
  approaches fail these.
- **Default analysis records** (2 cases). ACAS writes its default stock analysis records on first use; the migrated
  application holds them at a different moment, earlier in one case and not at all before a refusal in another.
- **Cash** (2 cases). Two payments on the same invoice are posted in the other order (their batch numbers and
  appropriations swapped), and with some payment amounts an open item is marked cleared where ACAS leaves it open.
- **Posting with a deleted customer** (1 case). ACAS posts the invoice; the migrated application stops with `SL122`.
- **Ledger enquiry for an unknown customer** (1 case). ACAS shows an empty ledger; the migrated application refuses.
- **Delivery address after a refused amendment** (1 case). ACAS loses the customer's delivery address; the migrated
  application keeps it.
- **Stock value limit** (1 case). ACAS caps a stock value at 99,999,999.99; the migrated application stores the full
  value.
- **An item code typed in lower case** (1 case). ACAS shows it as typed on the invoice line; the migrated application
  in upper case.
- **Order refusals** (1 case). ACAS refuses a back order that is too large (`ST204`) and an invalid due date
  (`ST005`); the migrated application answers with a zero-quantity refusal.
- **Period end over a read-only audit file** (1 case). ACAS carries on over the broken file, a defect of the
  original; the contract asks the migrated application to refuse and leave its stores as they were, and it does not.
- **No verdict** (4 crash cases). These proofs kill each side at a given write to a file. The migrated application
  did not make that write, so it was never killed, and Parity reports the case as an error.

18 of the 26 left stored data different from ACAS's: the first five groups, the posting, the delivery address and
the stock value.

## How it was made

- Bosun's slices workflow: survey the legacy, plan up to four slices (here: customers, invoicing, stock, cash and
  statements), and for each slice prove its behaviour against the audited legacy with Parity, check the error paths
  it inventoried from the source, build, verify and repair; then a conform step and a final audited check. Model:
  GPT-6.1 Sol.
- The agent had the ACAS source, the running legacy as a tool, and a task that states the interface: the
  operations, the stores, the messages and refusal codes, and the safety rules for faults. It wrote 48 proofs with
  174 cases.
- 3 hours 57 minutes, of a 4-hour budget. 62.4 million input tokens (58.5 million of them cached) and 386,000
  output tokens: about €12.70 ($14.60).
- One repair ended early when the model gateway refused a request, and one implement step stopped at its deadline,
  as the workflow intends. The final check therefore records two step errors (`proofs/evidence/final-check.json`);
  its build, tests, Parity verify and offline replay all passed.
- The application is 12 Rust files, about 5,600 lines. It has no unit tests of its own; the comparison with the
  legacy was its behavioural check.

For comparison, the coding agent alone, with the same model, task, access to the running legacy and a 4-hour budget,
stopped by itself after about 21 minutes per migration, at about €4.50 ($5.10); the Parity workflow used its full
time, at about €10.60 ($12.15) per migration on average.

## Build and run

- **The migrated application:** `target/README.md`. Rust and SQLite; it needs the seed stores, made from the dataset's
  seed records by `legacy/acas_sales/target/store.py`.
- **The legacy:** `legacy/README.md`. A Docker build that downloads ACAS 3.01.07 from SourceForge, checks its SHA-256,
  applies one build patch, compiles it with GnuCOBOL 3.2 and enters the seed data through its own screens.
- **The proofs:** `proofs/README.md`. They need both applications in one audit container (built from `legacy/`) and
  a Parity build newer than the current release: the Parity changes this case needed (COBOL record files, state
  after every step, a terminal screen view, a kill at an exact write) are not released yet.

## Limits

- Six migrations per approach, one application, one model and one generated set of cases: a small sample.
- This compares two ways of working, not Parity on its own: the approaches differ in workflow, time used and cost,
  and the Parity workflow was tuned over four pilots while the coding agent had one.
- 243 of the 320 hidden cases have their legacy side recorded under audit with repeated baselines; the other 77 are
  generated and their legacy side ran once.

## Links

- Results dataset (grades of every run, the generated data, the examiner's reference port and its mutants):
  https://huggingface.co/datasets/bosun-ai/acas-cobol-migration
- Blog post: TODO-LINK
- ACAS: https://sourceforge.net/projects/acas/ (release used:
  https://downloads.sourceforge.net/project/acas/acas-3.01.07.tar.gz)

## License and attribution

This repository is licensed under the GNU General Public License, version 2 only (`LICENSE`, `NOTICE`). The migrated
application is a translation of ACAS programs, and the drivers, proofs and data here quote ACAS's screens, messages
and record layouts, so the whole repository is distributed under ACAS's own licence.

ACAS, the Applewood Computers Accounting System, is copyright (c) Vincent Bryan Coen, 1976-2013 and later, and
licensed under the GNU General Public License version 2 only. Its source is not included here: the legacy build
downloads it from the upstream release. The video and the stills show ACAS running, to compare it with the migrated
application.
