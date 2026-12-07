# The legacy: ACAS 3.01.07 Sales and Stock on GnuCOBOL

The legacy is ACAS 3.01.07, the Applewood Computers Accounting System by Vincent Bryan Coen, as its author releases
it: the Sales Ledger with invoicing taken off Stock Control, and the posting of invoices and cash. It runs on GnuCOBOL
3.2 under Debian, with its SCREEN SECTION screens on a terminal and its data in Berkeley DB indexed, relative and
sequential files. Its behaviour is not changed; one patch lets it compile on GnuCOBOL 3.2.

The ACAS source is not in this repository. The build downloads it from SourceForge and checks it:

```
https://downloads.sourceforge.net/project/acas/acas-3.01.07.tar.gz
sha256 9b4932888ba79436cdd260d76c9b831a26838db83c3ebedff2832a8683f9fa30
```

## What is here

These are the evaluation harness's files for this case, in the harness's own layout, unchanged (their comments say
`bench/...`; here that is `legacy/...`; where they mention `hidden/`, that is the hidden suite and its tools, which
are not published). The Sales case reuses parts of an earlier Stock Control case, which is why there are two
directories.

| Path | What it is |
|---|---|
| `acas_sales/legacy/Dockerfile` | The legacy image: download and check ACAS, apply the patches, build with GnuCOBOL 3.2, make the seed through the screens; the final stage `audit` adds Parity |
| `acas_sales/legacy/image/legacy/build` | Compiles the Sales, Stock and General Ledger programs |
| `acas_sales/legacy/image/seedbuild/` | First-run set-up of ACAS through its own screens (company, dates, ledgers), then the stock items |
| `acas_stock/legacy/image/patches/` | The one patch: a relative key made unsigned, which GnuCOBOL 3.2 requires (ACAS 3.01.07 was written for GnuCOBOL 2) |
| `acas_stock/legacy/image/tools/`, `acas_stock/legacy/image/seed/` | Two small COBOL tools of ours: `stkload` loads the seed's stock items, history and suppliers from the CSV files in `seed/`; `stkexport` writes stock records out |
| `acas_stock/legacy/image/legacy/` | The environment (`env`) and a stand-in for `lpr` that keeps each print job as a file |
| `acas_stock/legacy/image/services/` | Resets the data files to the seed between journeys |
| `acas_stock/legacy/container.sh` | Starts one audit container with the capabilities Parity's audit needs, and copies a proof project, the built ACAS sources and the drivers into it |
| `acas_stock/driver/`, `acas_sales/driver/` | The screen drivers (below) |
| `acas_sales/proof/` | ACAS proved against itself under audit: 9 proofs touching every operation, the check that the legacy compares with itself |
| `acas_sales/target/` | The tools for the migrated side in the same container: start and reset the application, its HTTP driver, store faults, and `store.py`, which makes the seed stores (one SQLite file per ACAS data file) |
| `acas_sales/starter/` | The empty Rust crate a migration started from; its `Cargo.lock` is the crate set the target image vendors |

## How it is driven

Through its real terminal screens. The driver (`acas_sales/driver/acas_sales_driver.py`, with the stock operations
of `acas_stock/driver/`) starts each ACAS menu program on a pseudo-terminal, plays the screen through a terminal
emulator and types the keys an operator would. Each business operation (enter an invoice, print the invoices, post
a payment, add stock and so on) is one step; the driver answers with what the screens showed, as JSON, and every
refusal with ACAS's own code and message as shown. The programs run without root's file-permission override, so a
read-only data file is a fault for them as it would be for an operator. Print jobs are kept as files.

## Build and run

From the repository root, with Docker (buildx):

```sh
# The legacy alone (no Parity): ACAS built and seeded.
docker buildx build --load --target legacy -t acas-sales-legacy:0 --build-context stock=legacy/acas_stock \
  -f legacy/acas_sales/legacy/Dockerfile legacy/acas_sales

# Use it yourself: the menu programs on a terminal.
docker run --rm -it acas-sales-legacy:0 bash -c '. /opt/legacy/env && cp -a /opt/legacy/seed /opt/legacy/data && sales'
```

`sales` is the Sales Ledger menu, `stock` Stock Control; the seed's business date is 15/06/2026.

For the proofs, the image's `audit` stage adds Parity: pass a directory holding a `parity` binary as the `parity`
build context and tag it `acas-sales-legacy:1`. `proofs/README.md` goes on from there. The proofs need a Parity build
newer than the current release (0.3.0); the changes this case needed are not released yet.

## Security note

These scripts were written for a disposable, single-user audit container on a private machine. The audit container
runs with extra capabilities (`SYS_ADMIN`, `SYS_PTRACE`, `BPF` and others), no seccomp or AppArmor profile and no
network. Do not run them on a shared host.
