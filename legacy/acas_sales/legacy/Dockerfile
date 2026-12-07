# The legacy for the ACAS Sales + Stock case: ACAS 3.01.07 Sales, Stock and General Ledger built with GnuCOBOL 3.2,
# a seed made through the real screens, and (final stage) Parity, tini and the reset service for audits.
#
#   docker buildx build --load -t acas-sales-legacy:1 --build-context stock=bench/acas_stock \
#     --build-context parity=DIR_HOLDING_A_parity_BINARY -f bench/acas_sales/legacy/Dockerfile bench/acas_sales
#
# `--target legacy` builds the feasibility image (acas-sales-legacy:0) without Parity.
#
# `--build-arg ACAS_TRACE=1 -t acas-sales-legacy:1-trace` builds the coverage image of the hidden suite
# (hidden/coverage.py): every program compiled with -ftraceall and the runtime set to trace each process to
# /tmp/acas-trace.<pid>, appended ("%F %L %S": source file, line, statement). The graded image is built without it.
#
# Shared with the stock case (the `stock` context): the source patches, the case tools (stkload/stkexport), the
# environment, the lpr stand-in, the seed CSVs and the screen driver (driver/screen.py). Own: build, seedbuild/,
# driver/menus.py.

ARG BASE=debian:trixie-slim@sha256:a72b4433de1cf7d6bae0c4cee74d0547f58601a643b3375f070c51600d63b6b2

FROM ${BASE} AS source
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl patch \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /dl
COPY --from=stock legacy/image/patches/ /dl/patches/
RUN curl -fsSL -o acas.tgz https://downloads.sourceforge.net/project/acas/acas-3.01.07.tar.gz \
 && echo "9b4932888ba79436cdd260d76c9b831a26838db83c3ebedff2832a8683f9fa30  acas.tgz" | sha256sum -c - \
 && tar -xzf acas.tgz && mv ACAS-Sources src && rm acas.tgz \
 && for p in patches/*.patch; do patch -d src -p1 < "$p" || exit 1; done

FROM ${BASE} AS legacy-runtime
ARG ACAS_TRACE=
RUN apt-get update \
 && apt-get install -y --no-install-recommends gnucobol3 patch python3 python3-pexpect python3-pyte tmux \
 && rm -rf /var/lib/apt/lists/*
COPY --from=source /dl/src/ /opt/legacy/src/
COPY --from=stock legacy/image/tools/ /opt/legacy/tools/
COPY --from=stock legacy/image/legacy/env /opt/legacy/env
COPY --from=stock legacy/image/legacy/lpr /opt/legacy/bin/lpr
COPY legacy/image/legacy/build /opt/legacy/build
RUN ACAS_TRACE=$ACAS_TRACE /opt/legacy/build
COPY --from=stock driver/screen.py /opt/legacy/driver/
COPY driver/menus.py /opt/legacy/driver/

FROM legacy-runtime AS seed
COPY legacy/image/seedbuild/ /seedbuild/
COPY --from=stock legacy/image/seed/ /seedbuild/seed/
RUN cp /opt/legacy/driver/*.py /seedbuild/ && /seedbuild/make-seed

FROM legacy-runtime AS legacy
COPY --from=seed /opt/legacy/seed/ /opt/legacy/seed/

# ---------------------------------------------------------------------------------------------
# The audit container's image: the legacy, its seed, the reset service, Parity (container.sh adds the driver).
FROM legacy AS audit
ARG ACAS_TRACE=
RUN if [ -n "$ACAS_TRACE" ]; then printf '%s\n' 'set_trace true' 'trace_file +/tmp/acas-trace.$$' \
      'trace_format "%F %L %S"' >> /usr/share/gnucobol/config/runtime.cfg; fi
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl procps tini \
 && rm -rf /var/lib/apt/lists/*
COPY --from=stock legacy/image/services/ /case/services/
COPY --from=parity parity /usr/local/bin/parity
RUN chmod -R a+rX /case && /case/services/reset && parity --version
