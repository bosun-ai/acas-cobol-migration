#!/bin/sh
# The Parity driver for the legacy: business operations on the real ACAS screens (driver/acas_sales_driver.py).
. /opt/legacy/env
export PYTHONDONTWRITEBYTECODE=1 PARITY_SUBJECT="$1"
exec python3 "$(dirname "$0")/../driver/acas_sales_driver.py"
