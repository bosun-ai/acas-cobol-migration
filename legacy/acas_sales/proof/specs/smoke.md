# Smoke: every operation once

Each proof starts from the seed: customers ACME01 (check digit 4) and BRIG02 (5), the stock case's items, no
invoices yet, business date 2026-06-15.

## Customers

```parity
proof smoke.customers {
  time frozen at "2026-06-15T09:00:00Z"
  example new_customer { code = "NEWC01", address = "1 Road\\Town" }
  when created = create_customer(code = $code, name = "New Co", address1 = $address, creditLimit = 5000)
  when shown = customer(code = "NEWC012")
  when amended = amend_customer(code = "NEWC012", creditPeriod = 45, discount = "2.5")
  when amended_shown = customer(code = "NEWC012")
  when duplicate = create_customer(code = "ACME01", name = "Twice", address1 = $address)
  when no_ledger_yet = customer_ledger(code = "ACME014")
  when deleted = delete_customer(code = "NEWC012")
  when gone = customer(code = "NEWC012")
}
```

## An invoice taken off stock

```parity
proof smoke.invoice {
  time frozen at "2026-06-15T09:00:00Z"
  example two_lines { lines = [{ item = "BRKT-SHLF-200", quantity = 5, vat = 1 }, { item = "BR5", quantity = 1, discount = "10", vat = 1 }] }
  when entered = enter_invoice(customer = "ACME014", reference = "REF1", order = "ORD1", lines = $lines)
  when header = invoice(invoice = 1)
  when stock = item(stockNumber = "BRKT-SHLF-200")
  when over_stock = enter_invoice(customer = "BRIG025", lines = [{ item = "BRSH-SET-5", quantity = 99 }])
}
```

## Print, proof, post

```parity
proof smoke.runs {
  time frozen at "2026-06-15T09:00:00Z"
  example one_invoice { lines = [{ item = "BRKT-SHLF-200", quantity = 5, vat = 1 }] }
  when entered = enter_invoice(customer = "ACME014", reference = "REF1", order = "ORD1", lines = $lines)
  when unprinted = post_invoices()
  when printed = print_invoices()
  when proof = invoice_proof()
  when posted = post_invoices()
  when ledger = customer_ledger(code = "ACME014")
  when posted_header = invoice(invoice = 1)
}
```

## Amending a stock-linked invoice

```parity
proof smoke.amend {
  time frozen at "2026-06-15T09:00:00Z"
  example one_invoice { lines = [{ item = "BRKT-SHLF-200", quantity = 5, vat = 1 }] }
  when entered = enter_invoice(customer = "ACME014", lines = $lines)
  when amended = amend_invoice(invoice = 1, order = "ORD2", lines = [{ quantity = 3 }])
  when after = invoice(invoice = 1)
}
```

## Stock items

```parity
proof smoke.stock_items {
  time frozen at "2026-06-15T09:00:00Z"
  when created = create_item(stockNumber = "T-SMOKE-01", abbrev = "TS01", description = "Smoke test item", retailPrice = "1.50")
  when amended = amend_item(stockNumber = "T-SMOKE-01", location = "A-01-01", reorderPoint = 5)
  when renumbered = renumber_item(stockNumber = "T-SMOKE-01", newStockNumber = "T-SMOKE-02", newAbbrev = "TS02")
  when deleted = delete_item(stockNumber = "T-SMOKE-02")
  when all = items()
}
```

## Stock movements, reports and the cycle

```parity
proof smoke.stock_cycle {
  time frozen at "2026-06-15T09:00:00Z"
  when added = add_stock(item = "BS200", quantity = 10, unitCost = "0.80")
  when deducted = deduct_stock(item = "BS200", quantity = 4)
  when ordered = order(item = "BS200", onOrder = 50, dateOrdered = "2026-06-15", dateDue = "2026-06-30")
  when trail = audit()
  when audited = period_end(clearAudit = true)
  when valued = report(report = "valuation", fromStockNumber = "BRKT-SHLF-200", toStockNumber = "BRKT-SHLF-200")
  when cycled = end_of_cycle(clearPeriod = true)
  when moved = set_business_date(date = "2026-06-16")
  when today = business_date()
}
```

## A data file missing, then back

```parity
proof smoke.missing_store {
  time frozen at "2026-06-15T09:00:00Z"
  when missing = store_missing(file = "salesled.dat")
  when blank = customer(code = "ACME014")
  when restored = store_restore()
  when shown = customer(code = "ACME014")
}
```

## Two operators

```parity
proof smoke.two_operators {
  time frozen at "2026-06-15T09:00:00Z"
  example one_line { lines = [{ item = "BRKT-SHLF-200", quantity = 2, vat = 1 }] }
  when in_sales = customer(code = "ACME014", session = "a", stay = true)
  when locked_out = enter_invoice(customer = "BRIG025", lines = $lines, session = "b")
  when stock_locked = item(stockNumber = "BRKT-SHLF-200", session = "b")
  when a_leaves = customer(code = "BRIG025", session = "a")
  when b_enters = enter_invoice(customer = "BRIG025", lines = $lines, session = "b")
}
```

## Cash: a payment against a posted invoice, proved and posted; statements and aged debtors

```parity
proof smoke.cash {
  time frozen at "2026-06-15T09:00:00Z"
  example one_invoice { lines = [{ item = "BRKT-SHLF-200", quantity = 5, vat = 1 }] }
  when before_any_invoice = enter_payment(customer = "ACME014", amount = "10.00")
  when entered = enter_invoice(customer = "ACME014", reference = "REF1", order = "ORD1", lines = $lines)
  when before_posting = enter_payment(customer = "ACME014", amount = "10.00")
  when printed = print_invoices()
  when posted = post_invoices()
  when paid = enter_payment(customer = "ACME014", amount = "10.00")
  when proof = payment_proof()
  when cash_posted = post_payments()
  when statements = statement(message1 = "Thank you for your custom")
  when aged = aged_debtors()
}
```
