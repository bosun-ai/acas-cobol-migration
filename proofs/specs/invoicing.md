```parity
proof invoicing.lifecycle {
  time frozen at "2026-06-15T09:00:00Z"
  when entered = enter_invoice(customer = "ACME014", reference = "PROOF1", lines = [{ item = "BS200", quantity = 2, vat = 1 }])
  when header = invoice(invoice = 1)
  when printed = print_invoices()
  when reprinted = print_invoices()
  when proofed = invoice_proof()
  when reproofed = invoice_proof()
  when declined = post_invoices(confirm = "NO")
  when retained = invoice(invoice = 1)
  when posted = post_invoices(confirm = "YES")
  when ledger = customer_ledger(code = "ACME014")
  when repeated = post_invoices(confirm = "YES")
  when final = customer(code = "ACME014")
  then {
    assert steps.entered.ok.total == "9.04"
    assert steps.header.ok.reference == "PROOF1"
    assert steps.retained.ok.invoice == 1
    assert has(steps.ledger.ok.openItems)
    assert has(result.ok)
  }
  @stores
}
```

```parity
proof invoicing.amend_quantity_refusal {
  time frozen at "2026-06-15T09:00:00Z"
  when entered = enter_invoice(customer = "BRIG025", lines = [{ item = "BR5", quantity = 1, vat = 2 }])
  when refused = amend_invoice(invoice = 1, reference = "CHANGED", lines = [{ item = "BR5", quantity = 2, vat = 1 }])
  when after = invoice(invoice = 1)
  then {
    assert steps.refused.refused.code == "AMEND_QUANTITY_LOOP"
    assert steps.refused.refused.message == "00001"
    legacy { assert screen of refused shows "00001" }
    assert result.ok.reference == ""
  }
  @stores
  @refused_on_screen
}
```

```parity
proof invoicing.entry_refusals {
  example restart { kind = 0 lines = [{ item = "BS200", quantity = 1, vat = 1 }] code = "TYPE_ZERO_RESTARTS" message = "" }
  example credit { kind = 3 lines = [{ item = "BS200", quantity = 1, vat = 1 }] code = "CREDIT_NOTES_NOT_DRIVEN" message = "" }
  example invalid_type { kind = 9 lines = [{ item = "BS200", quantity = 1, vat = 1 }] code = "TYPE_REJECTED" message = "0" }
  example insufficient { kind = 2 lines = [{ item = "BS200", quantity = 61, vat = 1 }] code = "QUANTITY_ABOVE_STOCK_HELD" message = "00060" }
  example invalid_vat { kind = 2 lines = [{ item = "BS200", quantity = 1, vat = 9 }] code = "VAT_CODE_REJECTED" message = "9" }
  time frozen at "2026-06-15T09:00:00Z"
  when refused = enter_invoice(customer = "ACME014", type = $kind, lines = $lines)
  when after = item(stockNumber = "BRKT-SHLF-200")
  then {
    assert steps.refused.refused.code == examples.code
    assert steps.refused.refused.message == examples.message
    legacy { assert screen of refused shows "Type" }
    assert result.ok.quantityHeld == 60
  }
  @stores
  @refused_on_screen
}
```

```parity
proof invoicing.pages {
  example six { lines = [{ item = "BS200", quantity = 1, vat = 1 }, { item = "BR5", quantity = 1, vat = 2 }, { item = "BS200", quantity = 1, vat = 3 }, { item = "BS200", quantity = 1, vat = 1 }, { item = "BR5", quantity = 1, vat = 2 }, { item = "BS200", quantity = 1, vat = 3 }] }
  generate 12 cases {
    lines = list 6..20 of { item = "BS200", quantity = 1, discount = "12.34", vat = 1 }
  }
  time frozen at "2026-06-15T09:00:00Z"
  when entered = enter_invoice(customer = "BRIG025", reference = "PAGES", lines = $lines, carriage = "1.23", carriageVat = "0.25", days = 99, lateChargeDays = 0)
  when stored = invoice(invoice = 1)
  when printed = print_invoices()
  when proofed = invoice_proof()
  when posted = post_invoices(confirm = "YES")
  when after = customer_ledger(code = "BRIG025")
  then {
    assert has(steps.entered.ok)
    assert steps.stored.ok.reference == "PAGES"
    assert has(result.ok.openItems)
  }
  @stores
}
```

```parity
proof invoicing.readonly_audit {
  time frozen at "2026-06-15T09:00:00Z"
  when seeded = enter_invoice(customer = "ACME014", lines = [{ item = "BS200", quantity = 1, vat = 1 }])
  when broken = store_readonly(file = "staudit.dat")
  when refused = enter_invoice(customer = "BRIG025", lines = [{ item = "BR5", quantity = 1, vat = 1 }])
  when mended = store_restore()
  when after = customer(code = "BRIG025")
  then {
    assert steps.refused.refused.code == "SL190"
    assert steps.refused.refused.message == "SL190 Error on Writing to Audit File 48 Output Denied / SL006 Note Details & Hit Return to continue"
    legacy { assert screen of refused shows "SL190 Error on Writing to Audit File" }
    assert has(result.ok)
  }
  @stores_held_refused_invoice_stockctl_staudit_system
  @refused_on_screen
}
```

```parity
proof invoicing.atomic_entry {
  time frozen at "2026-06-15T09:00:00Z"
  fault kill after write 1 to legacy "parity://workspace/data/stockctl.dat" target "parity://workspace/data/invoice.db"
  when crashed = enter_invoice(customer = "ACME014", lines = [{ item = "BS200", quantity = 2, vat = 1 }, { item = "BR5", quantity = 1, vat = 2 }])
  when after = customer(code = "ACME014")
  then {
    assert steps.crashed.result.interrupted
    target { assert state is all or nothing at crashed }
    assert has(result.ok)
  }
  @stores
}
```

```parity
proof invoicing.readonly_stock {
  time frozen at "2026-06-15T09:00:00Z"
  when seeded = enter_invoice(customer = "ACME014", lines = [{ item = "BS200", quantity = 1, vat = 1 }])
  when broken = store_readonly(file = "stockctl.dat")
  when refused = enter_invoice(customer = "BRIG025", lines = [{ item = "BR5", quantity = 1, vat = 1 }])
  when mended = store_restore()
  when after = invoice(invoice = 1)
  then {
    assert steps.refused.refused.message == "Read Stock Error : 47  Input Denied / SL006 Note Details & Hit Return to continue"
    legacy { assert screen of refused shows "Read Stock Error" }
    assert result.ok.customer == "ACME014"
  }
  @stores_held_refused_invoice_stockctl_staudit_system
  @refused_on_screen
}
```

```parity
proof invoicing.field_boundaries {
  example upper { reference = "ABCDEFGHIJ" order = "a" date = "2026-06-15" kind = 1 days = 0 lines = [{ item = "BS200", quantity = 1, discount = "00.00", vat = 1 }] }
  generate 16 cases {
    reference = one of ["", "a", "ABCDEFGHIJ", "abcdefghij"]
    order = one of ["", "A", "0123456789"]
    date = one of ["2026-06-15", "2024-02-29", "2026-01-01", "2026-12-31"]
    kind = one of [1, 2, 4]
    days = one of [0, 1, 99]
    lines = one of [[{ item = "BS200", quantity = 1, discount = "00.00", vat = 1 }], [{ item = "BR5", quantity = 1, discount = "99.99", vat = 2 }], [{ item = "BS200", quantity = 60, discount = "12.34", vat = 3 }]]
  }
  time frozen at "2026-06-15T09:00:00Z"
  when created = create_customer(code = "INV003", name = "Invoice Boundary", address1 = "1 Road\\Town", lateCharges = "N", creditLimit = 99999, creditPeriod = 99)
  when entered = enter_invoice(customer = "INV0030", reference = $reference, order = $order, date = $date, type = $kind, days = $days, lines = $lines)
  when stored = invoice(invoice = 1)
  when printed = print_invoices()
  when proofed = invoice_proof()
  when posted = post_invoices(confirm = "YES")
  when after = customer_ledger(code = "INV0030")
  then {
    assert has(steps.entered.ok)
    assert steps.stored.ok.reference == examples.reference
    assert has(result.ok)
  }
  @stores
}
```

```parity
proof invoicing.warning_and_multiple {
  time frozen at "2026-06-15T09:00:00Z"
  when changed = amend_customer(code = "BRIG025", creditLimit = 0, creditPeriod = 0)
  when refused = enter_invoice(customer = "BRIG025", abortOnWarning = true, lines = [{ item = "BR5", quantity = 1, vat = 1 }])
  when after_refusal = customer(code = "ACME014")
  when accepted = enter_invoice(customer = "BRIG025", lines = [{ item = "BR5", quantity = 1, vat = 1 }])
  when receipt = enter_invoice(customer = "ACME014", type = 1, lines = [{ item = "BS200", quantity = 2, discount = "50.00", vat = 1 }])
  when proforma = enter_invoice(customer = "ACME014", type = 4, lines = [{ item = "BS200", quantity = 1, vat = 2 }])
  when readback = invoice(invoice = 3)
  when printed = print_invoices()
  when proofed = invoice_proof()
  when posted = post_invoices(confirm = "YES")
  when first_ledger = customer_ledger(code = "BRIG025")
  when second_ledger = customer_ledger(code = "ACME014")
  then {
    assert steps.refused.refused.code == "ABORTED_ON_WARNING"
    assert steps.refused.refused.message == "No Longer an Account Customer <<<"
    legacy { assert screen of refused shows "No Longer an Account Customer <<<" }
    assert steps.accepted.ok.warnings == ["No Longer an Account Customer <<<"]
    assert steps.receipt.ok.type == "receipt"
    assert steps.readback.ok.type == "pro-forma"
    assert has(result.ok)
  }
  @stores
  @refused_on_screen
}
```
