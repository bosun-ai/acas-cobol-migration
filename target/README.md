# acas-sales: ACAS Sales and Stock as a Rust and SQLite application

The migrated application, as the agent left it at the end of the round-3 run and its three Accept rounds (nothing
edited since; only the agent's tool configuration and the build output are left out). It passes 320 of 320 on the
development suite, every case of blind suites 1 and 2, and 148 of 158 on blind suite 3; see the repository README for
the 10 it does not.

It is a web server (axum) with one HTTP/JSON operation per business action of the legacy, and plain web pages over
them. Each ACAS data file is one SQLite file in `DATA_DIR` (`salesled.db`, `invoice.db`, `stockctl.db`, ...), its
tables and columns named after the ACAS records and fields. Each operation commits all its writes or none: on start
it rolls back anything a crash left half-done.

| File | What it does |
|---|---|
| `src/main.rs` | Start-up, the routes, and the operator sessions (a second operator is refused while the first holds the menu) |
| `src/store.rs` | The stores: opening the SQLite files that exist, one transaction across them per operation, crash recovery, refusals |
| `src/customers.rs` | Customers: check digits, create, amend, delete, display, the ledger enquiry; the business date |
| `src/invoices.rs` | Invoice entry and amendment, taking stock off with its audit trail; print, proof and posting runs |
| `src/cash.rs` | Payments, their appropriation, proof and posting; statements and aged debtors |
| `src/stock.rs` | Stock Control: items, additions, deductions, orders, the audit trail, reports, period end and end of cycle |
| `src/ui.rs` | The web pages. They show the results of runs and enquiries as JSON, not as the printed documents, and have no invoice enquiry or amendment page |

## Build and run

```sh
cargo build --release --locked                    # produces target/release/acas-sales
DATA_DIR=/path/to/stores PORT=8080 ./target/release/acas-sales
# open http://localhost:8080 ; /health answers {"status":"ok"}
```

`DATA_DIR` must hold the seed stores, one SQLite file per ACAS data file. Make them from the seed records in the
results dataset (`generated/acas_sales/target/seed-records.json`, sha256
`89e82b6e12515a2e0ebfcdfc339a4ed06a89b31a562eab69eb70cf4697faf205`, the records Parity decoded from the legacy's
seed) with the harness's store tool:

```sh
python3 legacy/acas_sales/target/store.py load seed-records.json /path/to/stores
```

The runs built it offline against vendored crates (`cargo build --release --offline`); the versions
are pinned in `Cargo.lock`. It ran as an unprivileged user, restarted after a kill (`legacy/acas_sales/target/bin/serve.sh`).
