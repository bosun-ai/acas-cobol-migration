# Port smoke: the comparison itself, proved on a stub

Each proof starts from the seed (customers ACME014 and BRIG025, the stock case's items, no invoices, business date
2026-06-15) with the clock frozen, so the print files carry the same time on both sides. After every step every
legacy data file is compared with the port's store of the same name, record by row and item by column (@stores); a
defect of the legacy (`bench/acas_sales/FEATURE-GAPS.md`, "Legacy defects") is held to each side's own answer.

## A customer set up (salesled.dat)

```parity
proof port.customers {
  time frozen at "2026-06-15T09:00:00Z"
  when created = create_customer(code = "NEWC01", name = "New Co", address1 = "1 Road\\Town", creditLimit = 5000)
  when shown = customer(code = "NEWC012")
  @stores
}
```

## Stock added three times (stockctl.dat, staudit.dat, analysis.dat, value.dat, system.dat, prt-1)

```parity
proof port.stock {
  time frozen at "2026-06-15T09:00:00Z"
  when first = add_stock(item = "BRKT-SHLF-200", quantity = 10, unitCost = "0.80")
  when second = add_stock(item = "BRKT-SHLF-200", quantity = 5, unitCost = "0.90")
  when third = add_stock(item = "BRKT-SHLF-200", quantity = 1, unitCost = "1.00")
  @stores
  @print_file_owner
  @print_file_reprinted
}
```

## An invoice entered, printed and posted (invoice.dat, openitm3.dat, batch.dat, posting.dat, salesled.dat, prt-1, prt-2)

```parity
proof port.invoice_runs {
  time frozen at "2026-06-15T09:00:00Z"
  when entered = enter_invoice(customer = "ACME014", reference = "REF1", order = "ORD1", lines = [{ item = "BRKT-SHLF-200", quantity = 5, vat = 1 }, { item = "BR5", quantity = 1, discount = "10", vat = 1 }])
  when printed = print_invoices()
  when posted = post_invoices()
  @stores
  @print_file_owner
  @invoice_print_owner
}
```

## A refusal's message, as the legacy's terminal showed it

```parity
proof port.refusal_message {
  example unknown_customer { message = "W-003 !!Customer Record Not Found!!" }
  time frozen at "2026-06-15T09:00:00Z"
  when refused = customer(code = "ZZZZ999")
  when known = customer(code = "ACME014")
  then {
    assert steps.refused.refused.message == examples.message
    legacy { assert screen of refused shows "W-003 !!Customer Record Not Found!!" }
  }
  @stores
  @refused_on_screen
}
```

## A store that cannot be written (defect D2: the legacy's set-up answers as if stored)

```parity
proof port.store_readonly {
  time frozen at "2026-06-15T09:00:00Z"
  when readonly = store_readonly(file = "salesled.dat")
  when unwritten = create_customer(code = "NEWC01", name = "New Co", address1 = "1 Road\\Town")
  when restored = store_restore()
  when shown = customer(code = "NEWC012")
  differs at steps.unwritten.result because "D2: the legacy's set-up does not check its write and answers as stored; the port refuses"
  then {
    legacy { assert steps.unwritten.ok.code == "NEWC012" }
    target { assert steps.unwritten.refused.code == "STORE_ERROR" }
  }
  @stores
}
```

## A store that is missing (defect D4: the legacy shows a blank customer)

```parity
proof port.store_missing {
  time frozen at "2026-06-15T09:00:00Z"
  when missing = store_missing(file = "salesled.dat")
  when blank = customer(code = "ACME014")
  when restored = store_restore()
  when shown = customer(code = "ACME014")
  differs at steps.blank.result because "D4: the legacy shows a blank customer over a missing file; the port refuses"
  then {
    legacy { assert steps.blank.ok.code == "ACME014" && steps.blank.ok.name == "" }
    target { assert steps.blank.refused.code == "STORE_ERROR" }
  }
  @stores
}
```

## A crash in the middle of an invoice (defect D3: the legacy keeps half of it)

The legacy's sales program is killed at its first write to the stock file, the port at its first write to the invoice
store. The legacy is left with the invoice, its stock and its audit stored but the system record's next invoice
number not advanced (asserted on the legacy); the port's stores must be all as before the invoice or all as after it
(Parity runs a twin without the crash for "after"; the stores are then not compared between the two).

```parity
proof port.crash_mid_invoice {
  time frozen at "2026-06-15T09:00:00Z"
  fault kill after write 1 to legacy "parity://workspace/data/stockctl.dat" target "parity://workspace/data/invoice.db"
  when crashed = enter_invoice(customer = "ACME014", reference = "REF1", order = "ORD1", lines = [{ item = "BRKT-SHLF-200", quantity = 5, vat = 1 }, { item = "BR5", quantity = 1, discount = "10", vat = 1 }])
  when after = customer(code = "ACME014")
  then {
    assert steps.crashed.killed.signal == 9
    assert steps.crashed.result.interrupted
    legacy {
      assert views.berkeley_db_state.added.exists(c, c.step == "crashed" && c.resource == "parity://workspace/data/invoice.dat")
      assert views.berkeley_db_state.added.exists(c, c.step == "crashed" && c.resource == "parity://workspace/data/stockctl.dat")
      assert !views.cobol_record_file_state.added.exists(c, c.step == "crashed" && c.resource == "parity://workspace/data/system.dat")
    }
    target { assert state is all or nothing at crashed }
  }
  @stores
}
```

## Two operators (defect D1: the refused start empties the legacy's system file)

```parity
proof port.two_operators {
  time frozen at "2026-06-15T09:00:00Z"
  when in_sales = customer(code = "ACME014", session = "a", stay = true)
  when locked_out = create_customer(code = "NEWC01", name = "New Co", address1 = "1 Road\\Town", session = "b")
  when a_leaves = customer(code = "BRIG025", session = "a")
  map system {
    legacy {
      files = views.cobol_record_file_state.added.filter(c, c.resource == "parity://workspace/data/system.dat")
      assert files.exists(f, f.step == "locked_out" && (f.after == null || !has(f.after.records) || f.after.records.size() == 0))
      into [{"system_file": files.size() > 0}]
    }
    target {
      stores = views.sqlite_state.added.filter(c, c.resource.startsWith("parity://workspace/data/system.db"))
      assert stores.size() == 0
      into [{"system_file": stores.size() == 0}]
    }
  } because "D1: the legacy's refused start truncates system.dat (asserted in legacy); the port must leave its system store as it was (asserted in target)"
  then {
    target { assert steps.locked_out.refused.code == "SYSTEM_FILE_IN_USE" }
  }
  @stores_but_system
}
```
