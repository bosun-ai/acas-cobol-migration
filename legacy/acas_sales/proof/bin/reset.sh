#!/bin/sh
# Reset: the case's workspace gets a fresh copy of the ACAS seed data files (WORKSPACE/data), readable by the
# legacy's user (root) only, and nothing set aside by a fault.
set -eu
rm -rf "$1/data" "$1/faults" && cp -a /opt/legacy/seed "$1/data" && chmod 700 "$1/data"
