```parity
proof cash-statements.lifecycle {
  time frozen at "2026-06-15T09:00:00Z"
  when invoiced = enter_invoice(customer = "ACME014", reference = "CASH1", lines = [{ item = "BS200", quantity = 2, vat = 1 }])
  when printed = print_invoices()
  when invoices_posted = post_invoices()
  when entered = enter_payment(customer = "ACME014", amount = "3.00", takeDeduction = false)
  when pending = customer_ledger(code = "ACME014")
  when proofed = payment_proof()
  when posted = post_payments()
  when ledger = customer_ledger(code = "ACME014")
  when aged = aged_debtors()
  when statements = statement(message1 = "Please remit", message2 = "Thank you")
  when after = customer(code = "ACME014")
  then {
    assert steps.entered.ok.batch == "1/001"
    assert steps.proofed.ok.totals.payments.Payments == "3.00"
    assert steps.ledger.ok.balance == "6.04"
    assert steps.ledger.ok.openItems[0].paid == "3.00"
    assert has(result.ok)
  }
  @stores
}
```

```parity
proof cash-statements.multiple_deductions_excess {
  time frozen at "2026-06-15T09:00:00Z"
  when first = enter_invoice(customer = "ACME014", lines = [{ item = "BS200", quantity = 2, vat = 1 }])
  when second = enter_invoice(customer = "BRIG025", lines = [{ item = "BR5", quantity = 1, vat = 1 }])
  when printed = print_invoices()
  when invoices_posted = post_invoices()
  when exact = enter_payment(customer = "ACME014", amount = "5.04", takeDeduction = true)
  when excess = enter_payment(customer = "BRIG025", amount = "20.00", takeDeduction = false)
  when proofed = payment_proof()
  when refused = post_payments(confirm = "NO")
  when retained = customer_ledger(code = "BRIG025")
  when posted = post_payments(confirm = "YES")
  when first_ledger = customer_ledger(code = "ACME014")
  when second_ledger = customer_ledger(code = "BRIG025")
  when aged = aged_debtors()
  when after = customer(code = "BRIG025")
  then {
    assert steps.proofed.ok.totals.payments.Payments == "25.04"
    assert steps.proofed.ok.totals.payments["Deductions Taken"] == "8.00"
    assert steps.refused.refused.code == "NOTHING_PRINTED"
    assert steps.refused.refused.message == ""
    legacy { assert screen of refused shows "OK to Post" }
    assert steps.first_ledger.ok.balance == "0.00"
    assert has(result.ok)
  }
  @stores
  @refused_on_screen
}
```
```parity
proof cash-statements.setup_refusals {
  time frozen at "2026-06-15T09:00:00Z"
  when refused = enter_payment(customer = "ACME014", amount = "1.00")
  when after_entry = customer(code = "BRIG025")
  when no_proof = payment_proof()
  when after_proof = customer(code = "ACME014")
  when no_post = post_payments()
  when after_post = customer(code = "BRIG025")
  when no_statement = statement()
  when after_statement = customer(code = "ACME014")
  when no_ageing = aged_debtors()
  when after_ageing = customer(code = "BRIG025")
  when entered = enter_invoice(customer = "ACME014", lines = [{ item = "BS200", quantity = 1 }])
  when unposted = enter_payment(customer = "ACME014", amount = "1.00")
  when after = invoice(invoice = 1)
  then {
    assert steps.refused.refused.message == "T-019 **Sales Transactions Not Posted** / S-015 Press Return To Continue"
    assert steps.no_proof.refused.message == "T-030 **No Payments To Correct/Proof/Post** / S-015 Press Return To Continue"
    assert steps.no_post.refused.message == "T-011 **Payments Not Proofed** / S-015 Press Return To Continue"
    assert steps.no_statement.refused.code == "T-019"
    assert steps.no_ageing.refused.code == "T-019"
    assert steps.unposted.refused.message == "T-028 Invoices Not Posted; Payment Entry Not Allowed / S-015 Press Return To Continue"
    legacy { assert screen of refused shows "T-019" }
    assert result.ok.invoice == 1
  }
  @stores
  @refused_on_screen
}
```
```parity
proof cash-statements.entry_refusals {
  example zero { customer = "ACME014" amount = "0.00" allocations = [] code = "ZERO_PAYMENT" message = "" }
  example unknown { customer = "ZZZZ999" amount = "1.00" allocations = [] code = "CUSTOMER_NOT_FOUND" message = "" }
  example too_high { customer = "ACME014" amount = "1.00" allocations = ["2.00"] code = "PAYMENT_TOO_HIGH" message = "Payment Too High" }
  time frozen at "2026-06-15T09:00:00Z"
  when entered = enter_invoice(customer = "ACME014", lines = [{ item = "BS200", quantity = 1 }])
  when printed = print_invoices()
  when posted = post_invoices()
  when refused = enter_payment(customer = $customer, amount = $amount, allocations = $allocations)
  when after = customer_ledger(code = "ACME014")
  then {
    assert steps.refused.refused.code == examples.code
    assert steps.refused.refused.message == examples.message
    legacy { assert screen of refused shows "Payment Data Entry" }
    assert result.ok.balance == "6.10"
    assert result.ok.openItems[0].paid == "0.00"
  }
  @stores
  @refused_on_screen
}
```
```parity
proof cash-statements.payment_boundaries {
  example penny { amount = "0.01" date = "2026-06-15" allocations = [] }
  generate 12 cases {
    amount = one of ["0.01", "1", "2.5", "2.52", "9999999.99"]
    date = one of ["2026-06-15", "2024-02-29", "2026-01-01", "2026-12-31"]
    allocations = one of [[], ["0.00"]]
  }
  time frozen at "2026-06-15T09:00:00Z"
  when created = create_customer(code = "THIRD0", name = "Cash Boundary", address1 = "1 Road\\Town", lateCharges = "N")
  when invoiced = enter_invoice(customer = "THIRD03", lines = [{ item = "BS200", quantity = 1, vat = 1 }])
  when printed = print_invoices()
  when invoices_posted = post_invoices()
  when entered = enter_payment(customer = "THIRD03", amount = $amount, date = $date, allocations = $allocations, takeDeduction = false)
  when pending = customer_ledger(code = "THIRD03")
  when proofed = payment_proof()
  when posted = post_payments()
  when after = customer_ledger(code = "THIRD03")
  then {
    assert has(steps.entered.ok)
    assert has(steps.proofed.ok)
    assert has(result.ok.openItems)
  }
  @stores
}
```
```parity
proof cash-statements.atomic_entry {
  time frozen at "2026-06-15T09:00:00Z"
  when invoiced = enter_invoice(customer = "ACME014", lines = [{ item = "BS200", quantity = 2, vat = 1 }])
  when printed = print_invoices()
  when invoices_posted = post_invoices()
  fault kill after write 1 to legacy "parity://workspace/data/openitm3.dat" target "parity://workspace/data/openitm3.db"
  when crashed = enter_payment(customer = "ACME014", amount = "3.00", takeDeduction = false)
  when ledger = customer_ledger(code = "ACME014")
  when after = customer(code = "ACME014")
  differs at steps.ledger.result because "The killed legacy payment leaves receipt and invoice allocation writes but not customer and system updates; the contract requires atomic target rollback or completion, so the restarted ledger must not reproduce the legacy partial-write state"
  then {
    assert steps.crashed.result.interrupted
    legacy {
      assert steps.ledger.ok.balance == "9.04"
      assert steps.ledger.ok.ageing.outstanding == "6.04"
      assert steps.ledger.ok.openItems[0].paid == "3.00"
    }
    target { assert state is all or nothing at crashed }
    assert has(result.ok)
  }
  @stores
}
```
```parity
proof cash-statements.report_boundaries {
  example current { date = "2026-06-15" account = "" message = "" }
  generate 14 cases {
    date = one of ["2026-06-15", "2026-05-17", "2026-05-16", "2026-04-17", "2026-04-16", "2026-03-18", "2026-03-17", "2025-06-15"]
    account = one of ["", "A", "ACME014", "acme014"]
    message = one of ["", "a", "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"]
  }
  time frozen at "2026-06-15T09:00:00Z"
  when invoiced = enter_invoice(customer = "ACME014", date = $date, lines = [{ item = "BS200", quantity = 1, vat = 1 }])
  when printed = print_invoices()
  when posted = post_invoices()
  when aged = aged_debtors()
  when repeated_ageing = aged_debtors()
  when statement_run = statement(account = $account, message1 = $message, message2 = $message)
  when repeated_statement = statement(account = $account, message1 = $message, message2 = $message)
  when after = customer_ledger(code = "ACME014")
  then {
    assert steps.aged == steps.repeated_ageing
    assert has(steps.repeated_statement.ok.statements)
    assert result.ok.balance == "6.52"
  }
  @stores
}
```
```parity
proof cash-statements.use_unapplied {
  time frozen at "2026-06-15T09:00:00Z"
  when first = enter_invoice(customer = "ACME014", lines = [{ item = "BS200", quantity = 1, vat = 1 }])
  when first_print = print_invoices()
  when first_post = post_invoices()
  when excess = enter_payment(customer = "ACME014", amount = "20.00")
  when proofed = payment_proof()
  when posted = post_payments()
  when credited = customer_ledger(code = "ACME014")
  when second = enter_invoice(customer = "ACME014", lines = [{ item = "BS200", quantity = 2, vat = 1 }])
  when second_print = print_invoices()
  when second_post = post_invoices()
  when allocated = enter_payment(customer = "ACME014", amount = "2.00", useUnapplied = true)
  when retained = customer_ledger(code = "ACME014")
  when refused = payment_proof()
  when after_proof = customer_ledger(code = "ACME014")
  when no_post = post_payments()
  when after = customer(code = "BRIG025")
  then {
    assert steps.credited.ok.unapplied == "17.48"
    assert steps.retained.ok.unapplied == "15.48"
    assert steps.retained.ok.openItems[1].paid == "2.00"
    assert steps.refused.refused.message == "T-030 **No Payments To Correct/Proof/Post** / S-015 Press Return To Continue"
    assert steps.no_post.refused.code == "T-011"
    legacy { assert screen of refused shows "T-030" }
    assert has(result.ok)
  }
  @stores
  @refused_on_screen
}
```
```parity
proof cash-statements.missing_system {
  time frozen at "2026-06-15T09:00:00Z"
  when broken = store_missing(file = "system.dat")
  when refused = enter_payment(customer = "ACME014", amount = "1.00")
  when mended = store_restore()
  when after = customer(code = "BRIG025")
  then {
    assert steps.refused.refused.code == "SYSTEM_SET_UP"
    assert steps.refused.refused.message == "Sales (3.01.18)      ACAS System Setup Routine - Level 1"
    legacy { assert screen of refused shows "ACAS System Setup Routine - Level 1" }
    assert result.ok.name == "Bright Homes"
  }
  @stores
  @refused_on_screen
}
```
```parity
proof cash-statements.multiple_allocations {
  time frozen at "2026-06-15T09:00:00Z"
  when created = create_customer(code = "THIRD0", name = "Allocation Customer", address1 = "Road\\Town", lateCharges = "N")
  when first = enter_invoice(customer = "THIRD03", date = "2026-03-17", lines = [{ item = "BS200", quantity = 1, vat = 1 }])
  when second = enter_invoice(customer = "THIRD03", date = "2026-04-16", lines = [{ item = "BS200", quantity = 1, vat = 1 }])
  when third = enter_invoice(customer = "THIRD03", date = "2026-05-16", lines = [{ item = "BS200", quantity = 1, vat = 1 }])
  when printed = print_invoices()
  when invoices_posted = post_invoices()
  when aged_before = aged_debtors()
  when entered = enter_payment(customer = "THIRD03", amount = "3.00", allocations = ["1.00", "1.00", "1.00"], takeDeduction = false)
  when pending = customer_ledger(code = "THIRD03")
  when proofed = payment_proof()
  when reproofed = payment_proof()
  when posted = post_payments()
  when ledger = customer_ledger(code = "THIRD03")
  when refused = post_payments()
  when after = customer_ledger(code = "THIRD03")
  then {
    assert steps.entered.ok.appropriations.size() == 3
    assert steps.proofed == steps.reproofed
    assert steps.refused.refused.message == "T-011 **Payments Not Proofed** / S-015 Press Return To Continue"
    legacy { assert screen of refused shows "T-011" }
    assert result.ok.openItems.size() == 3
  }
  @stores
  @refused_on_screen
}
```
