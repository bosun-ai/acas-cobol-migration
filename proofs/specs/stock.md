```parity
proof stock.movements_reports_cycle {
  time frozen at "2026-06-15T09:00:00Z"
  // The legacy item exporter bypasses stock.cbl menu entry; enter it explicitly.
  // stock.enquiry_defaults separately checks the contract-required enquiry behavior.
  when initialized = set_business_date(date = "2026-06-15")
  when initial = item(stockNumber = "BRKT-SHLF-200")
  when added = add_stock(item = "BS200", quantity = 3, unitCost = "2.50")
  when after_add = item(stockNumber = "BRKT-SHLF-200")
  when deducted = deduct_stock(item = "BRKT-SHLF-200", quantity = 2)
  when second = add_stock(item = "BRSH-SET-5", quantity = 4, unitCost = "3.25")
  when third = deduct_stock(item = "CHAIN-6MM-1M", quantity = 1)
  when ordered = order(item = "CH6", onOrder = 12, backOrdered = 2, dateOrdered = "2026-06-15", dateDue = "2026-07-01")
  when orders_read = item(stockNumber = "CHAIN-6MM-1M")
  when audit_read = audit()
  when valued = report(report = "valuation")
  when reordered = report(report = "reorder", selection = "all")
  when activity = report(report = "activity", selection = "all")
  when period = period_end(clearAudit = false)
  when retained = audit()
  when cleared = period_end(clearAudit = true)
  when empty = audit()
  when closed = end_of_cycle(clearPeriod = true, clearYear = true)
  when final = items()
  when dated = set_business_date(date = "2026-06-30")
  when date_read = business_date()
  then {
    assert steps.after_add.ok.quantityHeld == steps.initial.ok.quantityHeld + 3
    assert steps.orders_read.ok.onOrder == 12
    assert steps.closed.ok.clearedPeriod
    assert result.ok.date == "2026-06-30"
  }
  @stores
}
```

```parity
proof stock.crud_renumber {
  time frozen at "2026-06-15T09:00:00Z"
  when created = create_item(stockNumber = "PROOF-ITEM-01", abbrev = "PF1", description = "Proof item", supplier1 = "ACME014", salesAnalysisCode = "a1", purchaseAnalysisCode = "a1")
  when new_read = item(stockNumber = "PROOF-ITEM-01")
  when amended = amend_item(stockNumber = "PROOF-ITEM-01", description = "Changed proof", location = "BIN-1", retailPrice = "12.34", averageCost = "1.2345", reorderPoint = 2, reorderQuantity = 6)
  when changed_read = item(stockNumber = "PROOF-ITEM-01")
  when renumbered = renumber_item(stockNumber = "PROOF-ITEM-01", newStockNumber = "PROOF-ITEM-02", newAbbrev = "PF2")
  when browsed = items()
  when renamed_read = item(stockNumber = "PROOF-ITEM-02")
  when deleted = delete_item(stockNumber = "PROOF-ITEM-02")
  when final = items()
  then {
    assert steps.new_read.ok.quantityHeld == 0
    assert steps.changed_read.ok.averageCost == "1.2345"
    assert steps.renamed_read.ok.abbrev == "PF2"
    assert !result.ok.items.exists(i, i.stockNumber == "PROOF-ITEM-02")
  }
  @stores
}
```
```parity
proof stock.create_refusals {
  example blank {
    number = "REFUSAL-01"
    abbrev = ""
    supplier = ""
    sales = ""
    purchase = ""
    code = "ST102"
    message = "ST102 Abbreviated Stock number Must be present"
  }
  example supplier {
    number = "REFUSAL-01"
    abbrev = "RF1"
    supplier = "BAD9999"
    sales = ""
    purchase = ""
    code = "ST101"
    message = "ST101 Supplier not found"
  }
  example sales {
    number = "REFUSAL-01"
    abbrev = "RF1"
    supplier = ""
    sales = "zz"
    purchase = ""
    code = "ST110"
    message = "ST110 Cannot find Sales Ledger Analysis Code"
  }
  example purchase {
    number = "REFUSAL-01"
    abbrev = "RF1"
    supplier = ""
    sales = ""
    purchase = "zz"
    code = "ST111"
    message = "ST111 Cannot find Purchase Ledger Analysis Code"
  }
  example duplicate_number {
    number = "BRKT-SHLF-200"
    abbrev = "NEW1"
    supplier = ""
    sales = ""
    purchase = ""
    code = "ST113"
    message = "ST113 Abbreviated Stock Number is already on file"
  }
  example duplicate_abbrev {
    number = "REFUSAL-01"
    abbrev = "BS200"
    supplier = ""
    sales = ""
    purchase = ""
    code = "ST116"
    message = "ST116 Stock Number is already on file"
  }
  time frozen at "2026-06-15T09:00:00Z"
  when refused = create_item(stockNumber = $number, abbrev = $abbrev, supplier1 = $supplier, salesAnalysisCode = $sales, purchaseAnalysisCode = $purchase)
  when next = item(stockNumber = "CHAIN-6MM-1M")
  then {
    assert steps.refused.refused.code == examples.code
    assert steps.refused.refused.message == examples.message
    legacy {
      assert views.berkeley_db_state.added.exists(c, c.step == "refused" && c.resource == "parity://workspace/data/analysis.dat" && c.after.records.size() == 16)
      assert views.berkeley_db_state.added.exists(c, c.step == "refused" && c.resource == "parity://workspace/data/value.dat" && c.after.records.size() == 16)
    }
    legacy { assert screen of refused shows (examples.code == "ST101" ? "Supplier not found" : examples.message) }
    assert result.ok.abbrev == "CH6"
  }
  @stores
  @refused_on_screen
}
```
```parity
proof stock.close_requires_reports {
  time frozen at "2026-06-15T09:00:00Z"
  when refused = end_of_cycle(clearPeriod = true, clearYear = false)
  when after = item(stockNumber = "BRSH-SET-5")
  when noop = end_of_cycle(clearPeriod = false, clearYear = false)
  when stored = audit()
  then {
    assert steps.refused.refused.code == "S-045"
    assert steps.refused.refused.message == "You have NOT run audit reports / S-045 Press Return For Menu"
    legacy { assert screen of refused shows "You have NOT run audit reports" }
    assert !steps.noop.ok.clearedPeriod
    assert has(result.ok.entries)
  }
  @stores
  @refused_on_screen
}
```
```parity
proof stock.readonly_stock {
  time frozen at "2026-06-15T09:00:00Z"
  when broken = store_readonly(file = "stockctl.dat")
  when refused = add_stock(item = "BS200", quantity = 1, unitCost = "1.00")
  when mended = store_restore()
  when after = item(stockNumber = "BRKT-SHLF-200")
  then {
    assert steps.refused.refused.message == "ST201 Stock File not found 42 / S-045 Press Return For Menu"
    legacy { assert screen of refused shows "ST201 Stock File not found" }
    assert result.ok.quantityHeld == 60
  }
  @stores
  @refused_on_screen
}
```
```parity
proof stock.quantity_boundaries {
  example zero { quantity = 0 }
  generate 8 cases { quantity = one of [0, 1, -1, 60, 61, 999998, 999999, -999999] }
  time frozen at "2026-06-15T09:00:00Z"
  when moved = deduct_stock(item = "BS200", quantity = $quantity)
  when after = item(stockNumber = "BRKT-SHLF-200")
  when audit_read = audit()
  then {
    assert has(steps.after.ok.quantityHeld)
    assert has(result.ok.entries)
  }
  @stores
}
```
```parity
proof stock.business_date_boundaries {
  example leap { date = "2024-02-29" }
  example invalid { date = "2026-02-30" }
  generate 6 cases { date = one of ["2024-02-29", "2026-02-29", "2026-04-31", "2026-01-01", "2026-12-31", "2000-02-29"] }
  time frozen at "2026-06-15T09:00:00Z"
  when dated = set_business_date(date = $date)
  when stored = business_date()
  when next = item(stockNumber = "BRSH-SET-5")
  then { assert result.ok.abbrev == "BR5" }
  @stores
}
```
```parity
proof stock.form_boundaries {
  example maximum {
    description = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdef"
    location = "ABCDEFGHIJ"
    quantity = 999999
    retail = "9999999.99"
    cost = "9999999.9999"
    value = "999999999.99"
  }
  generate 8 cases {
    description = text matching "[A-Za-z0-9]{0,32}"
    location = text matching "[A-Za-z0-9]{0,10}"
    quantity = one of [0, 1, 999999]
    retail = one of ["0.00", "0.01", "9999999.99"]
    cost = one of ["0.0000", "0.0001", "9999999.9999"]
    value = one of ["0.00", "0.01", "999999999.99"]
  }
  time frozen at "2026-06-15T09:00:00Z"
  when created = create_item(stockNumber = "FORM-12345678", abbrev = "FORM123", description = $description, location = $location, quantityHeld = $quantity, reorderPoint = $quantity, reorderQuantity = $quantity, onOrder = $quantity, backOrdered = $quantity, salesOrdersOutstanding = $quantity, retailPrice = $retail, averageCost = $cost, stockValue = $value)
  when stored = item(stockNumber = "FORM-12345678")
  then {
    assert result.ok.description == examples.description
    assert result.ok.quantityHeld == examples.quantity
  }
  @stores
}
```
```parity
proof stock.readonly_audit {
  time frozen at "2026-06-15T09:00:00Z"
  when seeded = add_stock(item = "BS200", quantity = 1, unitCost = "1.00")
  when before = audit()
  when broken = store_readonly(file = "staudit.dat")
  when refused = add_stock(item = "BR5", quantity = 2, unitCost = "1.00")
  when mended = store_restore()
  when after = item(stockNumber = "BRSH-SET-5")
  when stored = audit()
  then {
    assert steps.refused.refused.message == "ST202 Audit File not found 37 / S-045 Press Return For Menu"
    legacy { assert screen of refused shows "ST202 Audit File not found" }
    assert result.ok.entries == steps.before.ok.entries
  }
  @stores
  @refused_on_screen
}
```
```parity
proof stock.missing_system {
  time frozen at "2026-06-15T09:00:00Z"
  when broken = store_missing(file = "system.dat")
  when refused = set_business_date(date = "2026-06-15")
  when mended = store_restore()
  // The legacy business_date exporter bypasses menu entry. Initialize only after
  // restoration; @stores still compares every store at the startup refusal.
  when initialized = set_business_date(date = "2026-06-15")
  when after = business_date()
  then {
    assert steps.refused.refused.code == "SYSTEM_SET_UP"
    assert steps.refused.refused.message == "Stock (3.01.19)      ACAS System Setup Routine - Level 1"
    legacy { assert screen of refused shows "ACAS System Setup Routine - Level 1" }
    assert result.ok.date == "2026-06-15"
  }
  @stores
  @refused_on_screen
}
```
```parity
proof stock.readonly_system {
  time frozen at "2026-06-15T09:00:00Z"
  when broken = store_readonly(file = "system.dat")
  when refused = set_business_date(date = "2026-06-16")
  when mended = store_restore()
  // As above, use actual stock menu entry rather than the enquiry exporter shortcut.
  when initialized = set_business_date(date = "2026-06-15")
  when after = business_date()
  then {
    assert steps.refused.refused.code == "ST004"
    assert steps.refused.refused.message == "ST004 Problem with opening system file. Hit return to clear"
    legacy { assert screen of refused shows "ST004 Problem with opening system file." }
    assert result.ok.date == "2026-06-15"
  }
  @stores
  @refused_on_screen
}
```
```parity
proof stock.report_ranges {
  example full {
    first = "BRKT-SHLF-200"
    last = "WD-OIL-500ML"
    low = ""
    high = ""
  }
  example abbreviated {
    first = ""
    last = ""
    low = "BR5"
    high = "WD500"
  }
  time frozen at "2026-06-15T09:00:00Z"
  when valued = report(report = "valuation", fromStockNumber = $first, toStockNumber = $last, fromAbbrev = $low, toAbbrev = $high)
  when under = report(report = "reorder", selection = "understocked", fromStockNumber = $first, toStockNumber = $last, fromAbbrev = $low, toAbbrev = $high)
  when out = report(report = "reorder", selection = "out-of-stock", fromStockNumber = $first, toStockNumber = $last, fromAbbrev = $low, toAbbrev = $high)
  when ordered = report(report = "reorder", selection = "on-order", fromStockNumber = $first, toStockNumber = $last, fromAbbrev = $low, toAbbrev = $high)
  when current = report(report = "activity", selection = "current-period", fromStockNumber = $first, toStockNumber = $last, fromAbbrev = $low, toAbbrev = $high)
  when history = report(report = "activity", selection = "to-date", fromStockNumber = $first, toStockNumber = $last, fromAbbrev = $low, toAbbrev = $high)
  when stored = items()
  then { assert result.ok.items.size() == 36 }
  @stores
}
```
```parity
proof stock.atomic_movement {
  time frozen at "2026-06-15T09:00:00Z"
  when seeded = add_stock(item = "BR5", quantity = 1, unitCost = "1.00")
  when before = item(stockNumber = "BRKT-SHLF-200")
  fault kill after write 1 to legacy "parity://workspace/data/staudit.dat" target "parity://workspace/data/staudit.db"
  when crashed = add_stock(item = "BS200", quantity = 3, unitCost = "2.50")
  when next = item(stockNumber = "CHAIN-6MM-1M")
  then {
    assert steps.crashed.result.interrupted
    target { assert state is all or nothing at crashed }
    assert result.ok.abbrev == "CH6"
  }
  @stores
}
```
```parity
proof stock.report_refusals {
  example reversed {
    first = "ZZZZ"
    last = "AAAA"
    low = ""
    high = ""
    code = "ST307"
    line = "ST307 Stock From MUST be less than Stock To"
  }
  example mixed {
    first = "BRKT-SHLF-200"
    last = ""
    low = "BR5"
    high = ""
    code = "ST304"
    line = "ST304 You cannot specify both Stock AND Abrev numbers"
  }
  example reversed_abbrev {
    first = ""
    last = ""
    low = "ZZZ"
    high = "AAA"
    code = "ST308"
    line = "ST308 Abrev From MUST be less than Abrev To"
  }
  example absent {
    first = "ZZZZZZZZZZZZZ"
    last = ""
    low = ""
    high = ""
    code = "ST306"
    line = "ST306 Stock Number not found"
  }
  time frozen at "2026-06-15T09:00:00Z"
  when refused = report(report = "valuation", fromStockNumber = $first, toStockNumber = $last, fromAbbrev = $low, toAbbrev = $high)
  when next = item(stockNumber = "BRSH-SET-5")
  then {
    assert steps.refused.refused.code == examples.code
    assert steps.refused.refused.message == examples.line + " / S-015 Press Return To Continue"
    legacy { assert screen of refused shows examples.line }
    assert result.ok.abbrev == "BR5"
  }
  @stores
  @refused_on_screen
}
```
```parity
proof stock.missing_suppliers {
  time frozen at "2026-06-15T09:00:00Z"
  when broken = store_missing(file = "purchled.dat")
  when refused = create_item(stockNumber = "FAULT-ITEM", abbrev = "FAULT")
  when mended = store_restore()
  when next = item(stockNumber = "CHAIN-6MM-1M")
  then {
    assert steps.refused.refused.message == "ST104 Purchase Ledger not yet set up, Aborting / S-045 Press Return For Menu"
    legacy { assert screen of refused shows "ST104 Purchase Ledger not yet set up, Aborting" }
    assert result.ok.abbrev == "CH6"
  }
  @stores
  @refused_on_screen
}
```
```parity
proof stock.renumber_order_refusal {
  time frozen at "2026-06-15T09:00:00Z"
  when ordered = order(item = "BS200", onOrder = 1)
  when refused = renumber_item(stockNumber = "BRKT-SHLF-200", newStockNumber = "RENUMBER-NEW", newAbbrev = "RN1")
  when after = item(stockNumber = "BRKT-SHLF-200")
  then {
    assert steps.refused.refused.message == "ST109 Cannot Renumber record as Order values exist"
    legacy { assert screen of refused shows "ST109 Cannot Renumber record as Order values exist" }
    assert result.ok.onOrder == 1
  }
  @stores
  @refused_on_screen
}
```
```parity
proof stock.delete_nonzero_refusal {
  time frozen at "2026-06-15T09:00:00Z"
  when refused = delete_item(stockNumber = "BRKT-SHLF-200")
  when after = item(stockNumber = "BRKT-SHLF-200")
  then {
    assert steps.refused.refused.message == "ST107 Cannot Delete record as non zero values exist"
    legacy { assert screen of refused shows "ST107 Cannot Delete record as non zero values exist" }
    assert result.ok.quantityHeld == 60
  }
  @stores
  @refused_on_screen
}
```
```parity
proof stock.operator_contention {
  time frozen at "2026-06-15T09:00:00Z"
  when held = customer(code = "ACME014", session = "a", stay = true)
  when refused = add_stock(item = "BS200", quantity = 1, unitCost = "1.00", session = "b")
  when released = customer(code = "BRIG025", session = "a")
  then {
    assert steps.refused.refused.message == "ST004 Problem with opening system file. Hit return to clear"
    legacy { assert screen of refused shows "ST004 Problem with opening system file." }
    assert result.ok.name == "Bright Homes"
  }
  @stores_but_system
  map held_system {
    legacy {
      changes = views.cobol_record_file_state.added.filter(c, c.resource == "parity://workspace/data/system.dat")
      assert changes.exists(c, c.step == "refused" && c.before.records.size() == 4 && c.after.records.size() == 0)
      into [{"system.dat preserved by port": changes.size() >= 0}]
    }
    target {
      changes = views.sqlite_state.added.filter(c, c.resource.contains("/system.db/"))
      assert changes.size() == 0
      into [{"system.dat preserved by port": changes.size() >= 0}]
    }
  } because "Legacy competing open-output truncates system.dat; the contract requires retaining every system row across contention, refusal and release"
  @refused_on_screen
}
```
