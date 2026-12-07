#!/bin/sh
# Run a built port in the foreground (Parity `serve`, ready on /health) on the stores in WORKSPACE/data. Parity's
# subject runs as root; the port runs as nobody, so it cannot change the proof project, the legacy, the examiner's
# files or a store the examiner made read-only, and it gets only what the task gives it (DATA_DIR, PORT, PATH, HOME)
# and, when a proof freezes the clock, Parity's clock shim (LD_PRELOAD, PARITY_CLOCK_FILE).
# A port killed by a signal (a crash a proof injects) is started again at once, as an operator would restart it;
# any other exit ends the service.
# Usage: serve.sh WORKSPACE [PORT_BIN]   (PORT_BIN defaults to /var/tmp/acas-port/acas-sales)
set -u
work=$1 bin=${2:-/var/tmp/acas-port/acas-sales}
sh "$(dirname "$0")/reset.sh" "$work" --if-missing
cd /tmp
pid=
trap '[ -n "$pid" ] && kill -TERM "$pid" 2>/dev/null; wait "$pid"; exit 0' TERM INT
while :; do
  env -i DATA_DIR="$work/data" PORT=8080 PATH=/usr/local/bin:/usr/bin:/bin HOME=/tmp \
    ${LD_PRELOAD:+LD_PRELOAD="$LD_PRELOAD"} ${PARITY_CLOCK_FILE:+PARITY_CLOCK_FILE="$PARITY_CLOCK_FILE"} \
    setpriv --reuid=nobody --regid=nogroup --clear-groups "$bin" &
  pid=$!
  wait "$pid"
  status=$?
  [ "$status" -eq 137 ] || exit "$status"
done
