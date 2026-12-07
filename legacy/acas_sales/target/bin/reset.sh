#!/bin/sh
# Reset a port's stores to the seed: WORKSPACE/data holds a fresh copy of the seed store files (one SQLite file per
# legacy data file), owned by the port's user, and nothing is set aside by a fault (WORKSPACE/faults).
# Usage: reset.sh WORKSPACE [--if-missing]   (--if-missing: only when there are no stores yet)
set -eu
work=$1 seed=/opt/acas-target/seed
if [ "${2:-}" = "--if-missing" ] && [ -d "$work/data" ]; then exit 0; fi
mkdir -p "$work"
rm -rf "$work/data" "$work/faults"
cp -R "$seed" "$work/data"
chown -R nobody:nogroup "$work/data"
