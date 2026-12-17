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
The video and the stills were recorded with the round-2 application first published here; the application in
`target/` is now the round-3 one described below.

## Summary

- The migrated application in `target/` passes every case of three of the four suites it was graded on: 320 of 320
  on the development suite, 148 of 148 and 163 of 163 on blind suites 1 and 2. On blind suite 3, the one suite no
  feedback came from, it passes 148 of 158 (94 %).
- It is one run of Bosun's round-3 workflow, followed by three short "Accept" rounds in which the differences found
  by blind suites 1 and 2 (and the development suite) were handed back as a tester's reports. Before those rounds the
  same port passed 135 of 158 (85 %) on blind suite 3.
- Of the 10 cases it still fails, 8 are defects of the port with two causes; the other 2 are defects of ACAS that the
  port does not copy (see "Where it still differs").
- Total model usage, first run and the three Accept rounds: 85.8 million input tokens (77.7 million of them cached)
  and about 600,000 output tokens, about €21, in 10 hours 43 minutes. Model usage is given in euros at list
  price throughout.
- Every suite compares, through Parity's own capture of both systems, every answer, every stored record after every
  step, the print files byte for byte, the refusal messages on the legacy's screen, crashes at each legacy write and
  two operators at once.
- The sample is small: round 3 had two runs of this workflow, and one of them was a pilot. This port is one of them
  plus its repair rounds.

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

Four suites, none of them shown to the agent:

- **The development suite**, 320 cases. It was written before any migration and checked against an examiner's
  reference migration. Since the first publication it was revised once (it no longer compares legacy internals such as
  system-record flags, the wording of storage faults, or ACAS bugs a migration need not copy), and the round-3
  workflow was tuned with its failures, so its score is a development score, not a blind one.
- **Blind suites 1, 2 and 3**, 148, 163 and 158 cases, written afterwards from the ACAS source and the task's
  contract only, and frozen before grading. A 149th case of blind suite 1 is left out: it kills the migrated
  application at its third write to one store, an implementation detail no migration is asked to match, and it gives
  no verdict on any migration graded.
- The Accept rounds fed back the failures of the development suite and blind suites 1 and 2, so those three are no
  longer blind for this port. **Blind suite 3 is the only one no finding came from.**

| | First run | Accept 1 (6 findings) | Accept 2 (4 findings) | Accept 3 (same 4, re-run) |
|---|---|---|---|---|
| Development suite (320) | 318 | 320 | 320 | 320 |
| Blind suite 1 (148) | 142 | 148 | 148 | 148 |
| Blind suite 2 (163) | 146 | 148 | 162 | 163 |
| Blind suite 3 (158) | 135 | 141 | 148 | 148 |
| Model usage | €12.85 | €4.10 | €2.30 | €1.75 |
| Time | 4 h 05 min | 2 h 37 min | 2 h 16 min | 1 h 44 min |

No case that passed broke in any Accept round.

The workflow's own checks: the first run ended with all 1,126 cases of its own proofs passing (46 proofs written by
the agent, 366 generated by the workflow's input sweeps, 12 by challenger agents); the last Accept round ended with
1,243 of 1,243. `proofs/` still holds the 48 proofs of the round-2 application as first published; the round-3 proof
set is not included.

## Where it still differs

10 of the 158 cases of blind suite 3 do not pass.

- **A long invoice proof report has no second page** (4 cases). When the Unapplied Sales Transaction Report (SL050)
  runs past one page, ACAS starts a new page with its heading; the migrated application carries on without one, so
  the print file differs.
- **"Date cleared" not set on some payments** (4 cases). When a payment uses a customer's unapplied cash, ACAS stores
  the payment date as the date the open item was cleared; the migrated application leaves it empty, so the stored
  open item differs.
- **Two ACAS defects the port does not copy** (2 cases). After a division by zero, ACAS's aged-debtors report prints
  a stale 4.00 as "% of O/S Invoices" where the migrated application prints 0.00; and ACAS prints a five-digit
  quantity that overflowed its field without its minus sign, where the migrated application prints the same stored
  value with it.

Where ACAS itself does worse (for example, a crash between two writes leaves a half-stored invoice), the contract asks
the migrated application for the safe behaviour, and the suites hold each side to their own.

## How it was made

- **The first run**, Bosun's round-3 slices workflow: survey the legacy, plan four slices (customers, invoicing, cash
  and statements, stock), and for each slice prove its behaviour against the audited legacy with Parity, build,
  verify, repair, and let a fresh challenger agent look for differences. Then a closing loop over the whole
  application: generate inputs for every operation (empty, one, maximum, one past, blank, state after another
  operation), compare both sides, repair, and repeat until nothing differs. Then a final audited check. Model:
  GPT-6.1 Sol, with GPT-6 Luna for small steps. 4 hours 05 minutes of a 5-hour budget.
- **The Accept rounds**: the differences were written up the way a tester reports them (what was done, what ACAS
  showed, what the new system showed). For each finding the workflow reproduces the steps on ACAS as Parity proofs,
  repairs the port, and verifies all proofs again.
- **Two runs ended with a "failed" status because of faults in our workflow, not in the port.** In the first run a
  per-slice sweep step never ran (a template passed a number to a text-only filter); the closing loop's sweeps did
  run, and every final check passed. Accept round 2 stopped its final check at a fixed 30-minute cap with proofs
  still unrun, and dropped the proofs of one finding whose name repeated an earlier round's. Both faults were fixed,
  and Accept round 3 re-ran the same four findings and passed.
- The application is 7 Rust files, about 6,300 lines. It has no unit tests of its own; the comparison with the
  legacy is its behavioural check.

### Compared with round 2 and with a coding agent alone

Averages per migration, on the current development suite and blind suite 1, before any Accept round:

| | Development suite (320) | Blind suite 1 (148) | Model usage per run |
|---|---|---|---|
| Bosun + Parity, round 2 (6 runs, first published here) | 294 (92 %) | 127 (86 %) | about €10.60 |
| Coding agent alone (Codex CLI, same model), round 2 (6 runs) | 195 (61 %) | 84 (57 %) | about €4.50 |
| Bosun + Parity, round 3 (2 runs, one a pilot) | 314 and 318 (98–99 %) | 144 and 142 (97 %, 96 %) | about €12.85 for the run here |
| Coding agent alone, round 3 (3 runs) | 227 (71 %) | 96 (65 %) | about €5.05 |

The coding agent improved too between rounds, with a clearer contract and no other change. The round-2 Parity
application first published here scored 294 of 320 on the earlier version of the development suite and 307 on the
current one.

## Build and run

- **The migrated application:** `target/README.md`. Rust and SQLite; it needs the seed stores, made from the dataset's
  seed records by `legacy/acas_sales/target/store.py`.
- **The legacy:** `legacy/README.md`. A Docker build that downloads ACAS 3.01.07 from SourceForge, checks its SHA-256,
  applies one build patch, compiles it with GnuCOBOL 3.2 and enters the seed data through its own screens.
- **The proofs:** `proofs/README.md`. They need both applications in one audit container (built from `legacy/`) and
  a Parity build newer than the current release: the Parity changes this case needed (COBOL record files, state
  after every step, a terminal screen view, a kill at an exact write) are not released yet.

## Limits

- Two round-3 runs, one of them a pilot; this port is one run plus three repair rounds. One application, one model.
- Only blind suite 3 is still blind for this port; the development suite and blind suites 1 and 2 supplied the
  findings of the Accept rounds.
- The round-3 workflow is partly written for this application's interface; a generic workflow does not yet reach
  this score.
- This compares ways of working, not Parity on its own: the approaches differ in workflow, time used and cost.
- Work on the remaining ACAS modules is in progress.

## Links

- Results dataset of round 2 (grades of every run, the generated data, the examiner's reference port and its mutants):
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
