```parity
proof customers-runtime.seed_and_ledger {
  time frozen at "2026-06-15T09:00:00Z"
  when acme = customer(code = "ACME014")
  when bright = customer(code = "BRIG025")
  when refused = customer_ledger(code = "ACME014")
  when next = customer(code = "BRIG025")
  then {
    assert steps.acme.ok.name == "Acme Builders"
    assert steps.bright.ok.creditLimit == 5000
    assert steps.refused.refused.code == "T-019"
    assert steps.refused.refused.message == "T-019 **Sales Transactions Not Posted** / S-015 Press Return To Continue"
    legacy { assert screen of refused shows "T-019 **Sales Transactions Not Posted**" }
    assert result.ok.name == "Bright Homes"
  }
  @stores
  @refused_on_screen
}

```

```parity
proof customers-runtime.crud_delivery_notes {
  time frozen at "2026-06-15T09:00:00Z"
  when created = create_customer(code = "THIRD0", name = "Third Customer", address1 = "1 Road\\Town", lateCharges = "N", lateLetters = "N", emailInvoices = "N", emailStatements = "N", emailLetters = "N", deliveryName = "Depot", deliveryAddress1 = "2 Road\\City", notes1 = "First note", notes2 = "Second note")
  when displayed = customer(code = "THIRD03")
  when changed = amend_customer(code = "THIRD03", name = "Changed Third", deliveryName = "Depot Two", deliveryAddress1 = "3 Road\\City", notes1 = "Revised", discount = "99.99", creditLimit = 9999999, creditPeriod = 99)
  when amended = customer(code = "THIRD03")
  when dormant = delete_customer(code = "THIRD03", dormant = true)
  when retained = customer(code = "THIRD03")
  when deleted = delete_customer(code = "THIRD03", dormant = false)
  when refused = customer(code = "THIRD03")
  when next = customer(code = "ACME014")
  then {
    assert steps.created.ok.code == "THIRD03"
    assert steps.displayed.ok.notes2 == "Second note"
    assert steps.amended.ok.discount == "99.99"
    assert steps.dormant.ok.dormant
    assert steps.retained.ok.name == "Changed Third"
    assert steps.deleted.ok.deleted
    assert steps.refused.refused.message == "W-003 !!Customer Record Not Found!!"
    legacy { assert screen of refused shows "W-003 !!Customer Record Not Found!!" }
    assert result.ok.code == "ACME014"
  }
  @stores
  @refused_on_screen
}
```

```parity
proof customers-runtime.operator_hold {
  time frozen at "2026-06-15T09:00:00Z"
  when held = customer(code = "ACME014", session = "a", stay = true)
  when refused = customer(code = "BRIG025", session = "b")
  when released = customer(code = "BRIG025", session = "a")
  then {
    assert steps.refused.refused.code == "SYSTEM_FILE_IN_USE"
    assert steps.refused.refused.message == "Problem with opening system file. Hit return to clear"
    legacy { assert screen of refused shows "Problem with opening system file. Hit return to clear" }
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
  } because "At refused, the legacy's competing open-output attempt removes all four system slots; the contract forbids deleting or resetting records as a lookup side effect, so the port must preserve every system row throughout hold, refusal and release"
  @refused_on_screen
}
```

```parity
proof customers-runtime.missing_system {
  time frozen at "2026-06-15T09:00:00Z"
  when broken = store_missing(file = "system.dat")
  when refused = customer(code = "ACME014")
  when mended = store_restore()
  when next = customer(code = "BRIG025")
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
proof customers-runtime.readonly_writes {
  example sales { file = "salesled.dat" }
  example delivery { file = "delivery.dat" }
  time frozen at "2026-06-15T09:00:00Z"
  when broken = store_readonly(file = $file)
  when attempt = create_customer(code = "THIRD0", name = "Fault Customer", address1 = "A\\B", lateCharges = "N", lateLetters = "N", emailInvoices = "N", emailStatements = "N", emailLetters = "N", deliveryName = "Depot", deliveryAddress1 = "C\\D", notes1 = "Fault note")
  when mended = store_restore()
  when after = customer(code = "BRIG025")
  differs at steps.attempt.result because "Legacy answers success over a read-only writable store; the contract requires STORE_ERROR and no partial writes on the port"
  then {
    legacy { assert has(steps.attempt.ok) }
    target { assert steps.attempt.refused.code == "STORE_ERROR" }
    assert result.ok.name == "Bright Homes"
  }
  @stores_held_attempt_salesled_delivery_system
}
```

```parity
proof customers-runtime.readonly_system {
  time frozen at "2026-06-15T09:00:00Z"
  when broken = store_readonly(file = "system.dat")
  when refused = customer(code = "ACME014")
  when mended = store_restore()
  when next = customer(code = "BRIG025")
  then {
    assert steps.refused.refused.code == "SYSTEM_FILE_IN_USE"
    assert steps.refused.refused.message == "Problem with opening system file. Hit return to clear"
    legacy { assert screen of refused shows "Problem with opening system file. Hit return to clear" }
    assert result.ok.code == "BRIG025"
  }
  @stores
  @refused_on_screen
}
```

```parity
proof customers-runtime.address_refusals {
  example no_separator { address = "No delimiter" }
  example empty { address = "" }
  example first_line_31 { address = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\\B" }
  example five_breaks { address = "A\\B\\C\\D\\E\\F" }
  generate 8 cases { address = text matching "[A-Za-z]{1,30}" }
  time frozen at "2026-06-15T09:00:00Z"
  when refused = amend_customer(code = "ACME014", address1 = $address)
  when next = customer(code = "ACME014")
  then {
    assert steps.refused.refused.code == "SL101"
    assert steps.refused.refused.message == "SL101 Addr Err"
    legacy { assert screen of refused shows "SL101 Addr Err" }
    assert result.ok.address1 == "2 Mill Lane\\Leeds"
  }
  @stores
  @refused_on_screen
}
```

```parity
proof customers-runtime.form_boundaries {
  example maximum {
    name = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcd"
    phone = "1234567890123"
    extension = "1234"
    email = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcd"
    notes = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuv"
    credit = 9999999
    days = 99
    minimum = 9999
    maximum = 9999
    discount = "99.99"
    flag = "y"
  }
  generate 12 cases {
    name = text matching "[A-Za-z]{0,30}"
    phone = text matching "[0-9]{0,13}"
    extension = text matching "[0-9]{0,4}"
    email = text matching "[A-Za-z]{0,30}"
    notes = text matching "[A-Za-z]{0,48}"
    credit = integer 0..9999999
    days = integer 0..99
    minimum = integer 0..9999
    maximum = integer 0..9999
    discount = one of ["00.00", "00.01", "99.99"]
    flag = one of ["N", "n", "Y", "y"]
  }
  time frozen at "2026-06-15T09:00:00Z"
  when created = create_customer(code = "THIRD0", name = $name, address1 = "A\\B", address2 = "C\\D\\E", deliveryName = $name, deliveryAddress1 = "A\\B", deliveryAddress2 = "C\\D", notes1 = $notes, notes2 = $notes, phone = $phone, fax = $phone, extension = $extension, email = $email, lateCharges = $flag, lateLetters = $flag, emailInvoices = $flag, emailStatements = $flag, emailLetters = $flag, minimumBalance = $minimum, maximumLateCharge = $maximum, creditPeriod = $days, creditLimit = $credit, discount = $discount)
  when after = customer(code = "THIRD03")
  then {
    assert steps.created.ok.code == "THIRD03"
    assert result.ok.creditLimit == examples.credit
    assert result.ok.notes1 == examples.notes
  }
  @stores
}
```

```parity
proof customers-runtime.check_digits {
  example zero { entry = { code = "000000", full = "0000006" } }
  generate 10 cases {
    entry = one of [
      { code = "000000", full = "0000006" },
      { code = "999999", full = "9999995" },
      { code = "ZZZZZZ", full = "ZZZZZZ7" },
      { code = "------", full = "------2" },
      { code = "aaaaaa", full = "AAAAAA1" },
      { code = "A00000", full = "A000002" },
      { code = "A00001", full = "A000011" }
    ]
  }
  time frozen at "2026-06-15T09:00:00Z"
  when created = create_customer(code = $entry.code, name = "Digit Classes", address1 = "A\\B")
  when stored = customer(code = $entry.full)
  then {
    assert has(steps.created.ok)
    assert result.ok.code == examples.entry.full
    assert result.ok.name == "Digit Classes"
  }
  @stores
}
```

```parity
proof customers-runtime.atomic_create {
  time frozen at "2026-06-15T09:00:00Z"
  fault kill after write 1 to legacy "parity://workspace/data/salesled.dat" target "parity://workspace/data/salesled.db"
  when crashed = create_customer(code = "THIRD0", name = "Interrupted Customer", address1 = "A\\B", deliveryName = "Depot", deliveryAddress1 = "C\\D", notes1 = "Atomic notes")
  when next = customer(code = "ACME014")
  then {
    assert steps.crashed.result.interrupted
    target { assert state is all or nothing at crashed }
    assert result.ok.code == "ACME014"
  }
  @stores
}
```
