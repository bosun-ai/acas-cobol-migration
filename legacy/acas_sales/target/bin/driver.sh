#!/bin/sh
# The Parity driver for a port: business operations over its HTTP/JSON interface (target/port_driver.py).
export PYTHONDONTWRITEBYTECODE=1 PARITY_SUBJECT="$1"
exec python3 "$(dirname "$0")/../port_driver.py"
