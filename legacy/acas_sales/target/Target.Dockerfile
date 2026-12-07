# The Rust/SQLite port's tooling next to the real ACAS Sales + Stock legacy: Parity audits legacy and target in one
# container, so the target's tools live in the legacy image.
#   docker buildx build --load -t acas-sales-target:1 --build-context vendor=DIR_OF_cargo_vendor \
#     --build-context stock=bench/acas_stock --build-context parity=DIR_HOLDING_A_parity_BINARY \
#     -f bench/acas_sales/target/Target.Dockerfile bench/acas_sales
# `parity` replaces the legacy image's Parity with the build the port proof needs (for now the temporary branch
# tmp-cobol-full-capture, see hidden/PARITY_COMMIT: record files, state per step, terminal_screen, fault kill, row maps).
FROM acas-sales-legacy:1
RUN apt-get update \
 && apt-get install -y --no-install-recommends gcc libc6-dev sqlite3 util-linux \
 && rm -rf /var/lib/apt/lists/*
# Rust, pinned, minimal profile. Cargo's registry and build output go to per-user paths, not into the image.
ENV RUSTUP_HOME=/opt/rust/rustup CARGO_HOME=/opt/rust/cargo PATH=/opt/rust/cargo/bin:$PATH
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | \
      sh -s -- -y --profile minimal --default-toolchain 1.99.1 --no-modify-path \
 && rustc --version && rm -rf /opt/rust/rustup/downloads /opt/rust/rustup/tmp && chmod -R a+rX /opt/rust
# The crates of starter/Cargo.lock (the stock case's), vendored; Cargo builds offline from them.
COPY --from=vendor . /opt/vendor
COPY --from=stock cargo-config.toml /opt/rust/cargo/config.toml
COPY --from=parity parity /usr/local/bin/parity
# The examiner's target tools: the seed stores (one SQLite file per legacy data file, made from the records Parity
# decoded from the legacy's seed: target/seed-records.json), the driver, the port's start and reset.
COPY target/ /opt/acas-target/
COPY starter/ /opt/acas-target/starter/
RUN python3 /opt/acas-target/store.py load /opt/acas-target/seed-records.json /opt/acas-target/seed \
 && chmod -R a+rX /opt/vendor /opt/acas-target && parity --version
