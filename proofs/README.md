# The Parity proofs

This is the Parity project the agent wrote while it migrated ACAS (trial t1), as it was at the end of the run.
Parity runs each proof as a journey on two subjects, the legacy (the real ACAS, through its terminal screens) and the
target (the migrated application, through its HTTP operations), and compares what each did. A proof passes only when
both sides are equal and its assertions hold.

| File | What it is |
|---|---|
| `Parityfile` | The two subjects, the store maps (each ACAS data file decoded with its copybook layout, against the SQLite table of the same name), the print-file maps, and the audit policy |
| `specs/*.md` | The 48 proofs, 174 cases, one file per slice of the work: customers, invoicing, stock (two files), cash and statements |
| `Parityfile.lock` | The locked proofs: Parity refuses a proof that changed since it was audited |
| `bin/` | The legacy's driver and reset commands the Parityfile names |
| `evidence/final-check.json` | The workflow's final check: build, tests, a fresh `parity verify`, an offline replay of its report |
| `evidence/final-check-verdicts.txt` | Parity's verdicts in that final check: 174 passed, none failed (colour codes removed) |

The final check records two step errors from earlier in the run (one repair ended by a refused model request, one
implement step stopped at its deadline); every check in it passed.

Not included: Parity's recordings of both sides (the final check's report alone is about 400 MB), and two directories
that the harness puts into the project when it starts the audit container (`legacy/acas_stock/legacy/container.sh`):
`driver/`, the screen drivers of `legacy/`, and `src/`, the ACAS copybooks and programs as built in the legacy image,
from which Parity reads the record layouts. The paths `/opt/...` and `/workspace/dst/...` are inside that container:
`/opt/legacy` is the legacy image, `/opt/acas-target` the target tools of `legacy/acas_sales/target`, and
`/workspace/dst` the migrated application.

## How a proof reads

```parity
proof invoicing.lifecycle {
  time frozen at "2026-06-15T09:00:00Z"
  when entered = enter_invoice(customer = "ACME014", reference = "PROOF1", lines = [{ item = "BS200", quantity = 2, vat = 1 }])
  when header = invoice(invoice = 1)
  when printed = print_invoices()
  when reprinted = print_invoices()
  when proofed = invoice_proof()
  when reproofed = invoice_proof()
  when declined = post_invoices(confirm = "NO")
  when retained = invoice(invoice = 1)
  when posted = post_invoices(confirm = "YES")
  when ledger = customer_ledger(code = "ACME014")
  when repeated = post_invoices(confirm = "YES")
  when final = customer(code = "ACME014")
  then {
    assert steps.entered.ok.total == "9.04"
    assert steps.header.ok.reference == "PROOF1"
    assert steps.retained.ok.invoice == 1
    assert has(steps.ledger.ok.openItems)
    assert has(result.ok)
  }
  @stores
}
```

1. **Before the journey**, Parity resets both sides to the same seed: on the legacy `bin/reset.sh` (a fresh copy of
   the ACAS seed data files), on the target `/opt/acas-target/bin/reset.sh` (a fresh copy of the seed stores, made
   from the same records). The clock is frozen on both, so the printed date and time compare too.
2. **The legacy.** Each `when` line is one business operation, typed on ACAS's screens by the driver: enter an
   invoice for customer ACME014 with two of item BS200, look it up, print the invoices twice, run the proof twice,
   answer NO and then YES to posting, look at the customer's ledger, post again, display the customer.
3. **The target.** Parity starts the migrated application and performs the same operations over HTTP.
4. **What is compared.**
   - Every step's answer, field by field: the invoice and its totals, the posting report, the ledger.
   - `@stores`: after every step, every record of every ACAS data file the case uses, decoded with ACAS's own
     copybooks, against the rows of the target's SQLite file of the same name. An invoice stored with a wrong VAT
     amount, stock taken off twice or a posting record with the wrong legend fails here, even when the answer on
     screen is right.
   - The print files (the invoices, the proof report, the posting report) byte for byte.
   - Everything else the subjects did, under `audit required`. The policy in the `Parityfile` names what may differ
     and why (each side's runtime libraries, the HTTP transport of the target's driver, the legacy's scratch files);
     anything not explained there fails the proof, and incomplete evidence gives no verdict.
5. **The assertions** (`then`) state what the agent expected to see; they must hold on both sides.

The other proofs cover refused entries and their messages, field limits, invoice pages and warnings, stock
movements, orders, reports and period end, payments with deductions and unapplied cash, statements and ageing, two
operators at once, missing and read-only data files, and a kill in the middle of an operation (`fault kill after
write N to <file>`), after which the target's stores must be all as before or all as after.

## Running them

You need the images of `legacy/README.md` with a Parity build that has the changes this case needed (COBOL record
files, state after every step, the terminal screen view, a kill at an exact write). They are not in a Parity release
yet; the current release (0.3.0) cannot run these proofs. From the repository root:

```sh
# 1. The legacy image with Parity (PARITY_DIR holds a parity binary).
docker buildx build --load -t acas-sales-legacy:1 --build-context stock=legacy/acas_stock \
  --build-context parity=PARITY_DIR -f legacy/acas_sales/legacy/Dockerfile legacy/acas_sales

# 2. The target tools beside it: Rust, the vendored crates, the seed stores.
#    seed-records.json comes from the dataset (generated/acas_sales/target/seed-records.json, sha256 in target/README.md).
cp seed-records.json legacy/acas_sales/target/
(cd legacy/acas_sales/starter && cargo vendor --locked ../../../vendor)
docker buildx build --load -t acas-sales-target:1 --build-context vendor=vendor --build-context stock=legacy/acas_stock \
  --build-context parity=PARITY_DIR -f legacy/acas_sales/target/Target.Dockerfile legacy/acas_sales

# 3. One audit container with these proofs, the built ACAS sources and the drivers in RUN_DIR/proof.
CASE=legacy/acas_sales SOURCES="copybooks sales stock" DRIVERS="legacy/acas_stock/driver legacy/acas_sales/driver" \
  sh legacy/acas_stock/legacy/container.sh acas-sales acas-sales-target:1 RUN_DIR proofs

# 4. The migrated application, built where the Parityfile expects it.
docker exec -u root acas-sales mkdir -p /workspace
docker cp target acas-sales:/workspace/dst
docker exec -u root -w /workspace/dst acas-sales cargo build --release --offline

# 5. Record the legacy under audit, then compare.
docker exec -u root -w /run-dir/proof acas-sales parity audit
docker exec -u root -w /run-dir/proof acas-sales parity verify
```

The migrated application's `Cargo.lock` is the starter's, so the vendored crates cover it.

## Security note

These scripts were written for a disposable, single-user audit container on a private machine. The container runs
with extra capabilities and no seccomp or AppArmor profile; the migrated application inside it runs as `nobody`. Do
not run them on a shared host.
