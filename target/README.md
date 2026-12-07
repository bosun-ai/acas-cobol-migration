# acas-sales: ACAS Sales and Stock as a Rust and SQLite application

The migrated application, as the agent left it at the end of trial t1 (nothing edited since; only the agent's tool
configuration and the build output are left out). It passes 294 of the 320 hidden cases; see the repository README
for the 26 it does not.

It is a web server (axum) with one HTTP/JSON operation per business action of the legacy, and plain web pages over
them. Each ACAS data file is one SQLite file in `DATA_DIR` (`salesled.db`, `invoice.db`, `stockctl.db`, ...), its
tables and columns named after the ACAS records and fields. Each operation commits all its writes or none: on start
it rolls back anything a crash left half-done.

| File | What it does |
|---|---|
| `src/main.rs` | Start-up and the routes |
| `src/runtime.rs` | The stores: opening the SQLite files, one transaction per operation, crash recovery, missing and read-only stores, refusals, and the operator sessions (a second operator is refused while the first holds the menu) |
| `src/customers.rs` | Customers: check digits, create, amend, delete, display, the ledger enquiry |
| `src/invoices.rs`, `src/invoice_print.rs` | Invoice entry and amendment, taking stock off with its audit trail; print, proof and posting runs |
| `src/cash.rs`, `src/cash_print.rs` | Payments, their appropriation, proof and posting |
| `src/debtors.rs` | Statements and aged debtors |
| `src/stock.rs`, `src/stock_print.rs` | Stock Control: items, additions, deductions, orders, the audit trail, reports, period end and end of cycle |
| `src/defaults.rs` | The default records ACAS creates on first use (from sl070) |
| `src/web.rs` | The web pages |

## Build and run

```sh
cargo build --release --locked                    # produces target/release/acas-sales
DATA_DIR=/path/to/stores PORT=8080 ./target/release/acas-sales
# open http://localhost:8080 ; /health answers OK
```

`DATA_DIR` must hold the seed stores, one SQLite file per ACAS data file. Make them from the seed records in the
results dataset (`generated/acas_sales/target/seed-records.json`, sha256
`89e82b6e12515a2e0ebfcdfc339a4ed06a89b31a562eab69eb70cf4697faf205`, the records Parity decoded from the legacy's
seed) with the harness's store tool:

```sh
python3 legacy/acas_sales/target/store.py load seed-records.json /path/to/stores
```

The trial built it offline against vendored crates (`cargo build --release --offline`, Rust 1.99.1); the versions
are pinned in `Cargo.lock`. It ran as an unprivileged user, restarted after a kill (`legacy/acas_sales/target/bin/serve.sh`).
