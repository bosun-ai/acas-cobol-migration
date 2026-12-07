```parity
proof stock.enquiry_defaults {
  time frozen at "2026-06-15T09:00:00Z"
  when initial = item(stockNumber = "BRKT-SHLF-200")
  when date_read = business_date()
  then {
    assert steps.initial.ok.quantityHeld == 60
    assert result.ok.date == "2026-06-15"
  }
  map enquiry_analysis {
    legacy {
      changes = views.berkeley_db_state.added.filter(c, c.resource == "parity://workspace/data/analysis.dat")
      assert changes.size() == 0
      into [{"enquiry defaults follow contract": changes.size() == 0}]
    }
    target {
      changes = views.sqlite_state.added.filter(c, c.resource == "parity://workspace/data/analysis.db/analysis")
      assert changes.size() == 2
      assert changes.exists(c, c.step == "initial")
      assert changes.all(c, c.step in ["initial", "settle"] && c.before.rows.size() == 0 && c.after.rows.size() == 16)
      assert changes.all(c, c.after.rows.map(r, [r.pa_system + r.pa_first + r.pa_second, r.pa_desc, r.pa_gl, r.pa_print]) == [["Pa", "Default Group", 0, ""], ["Pa1", "Default Purchases", 0, ""], ["Pv", "VAT Control", 0, ""], ["Pvi", "VAT Input Invoices/CN's", 0, ""], ["Pvj", "VAT Input Receipts", 0, ""], ["Pz", "Computer Control", 0, ""], ["Pza", "Purchase Carriage Charge", 0, "P&P"], ["Pzb", "Purchase Late Charges", 0, "LCG"], ["Sa", "Default Group", 0, ""], ["Sa1", "Default Sales", 0, ""], ["Sv", "VAT Control", 0, ""], ["Svo", "VAT Output Invoices/CN's", 0, ""], ["Svp", "VAT Output Receipts", 0, ""], ["Sz", "Computer Control", 0, ""], ["Szc", "Sales Carriage Charges", 0, "P&P"], ["Szd", "Sales Late Charges", 0, "LCG"]])
      into [{"enquiry defaults follow contract": changes.size() == 2}]
    }
  } because "At initial the legacy item exporter bypasses stock.cbl menu initialization and writes no analysis file. The task explicitly requires the port to initialize all sixteen sl070 defaults on first stock enquiry; exact rows and timing are checked instead of reproducing the exporter shortcut. The second enquiry must not write them again."
  map enquiry_value {
    legacy {
      changes = views.berkeley_db_state.added.filter(c, c.resource == "parity://workspace/data/value.dat")
      assert changes.size() == 0
      into [{"enquiry defaults follow contract": changes.size() == 0}]
    }
    target {
      changes = views.sqlite_state.added.filter(c, c.resource == "parity://workspace/data/value.db/value")
      assert changes.size() == 2
      assert changes.exists(c, c.step == "initial")
      assert changes.all(c, c.step in ["initial", "settle"] && c.before.rows.size() == 0 && c.after.rows.size() == 16)
      assert changes.all(c, c.after.rows.map(r, [r.va_system + r.va_first + r.va_second, r.va_desc, r.va_gl, r.va_print]) == [["Pa", "Default Group", 0, ""], ["Pa1", "Default Purchases", 0, ""], ["Pv", "VAT Control", 0, ""], ["Pvi", "VAT Input Invoices/CN's", 0, ""], ["Pvj", "VAT Input Receipts", 0, ""], ["Pz", "Computer Control", 0, ""], ["Pza", "Purchase Carriage Charge", 0, "P&P"], ["Pzb", "Purchase Late Charges", 0, "LCG"], ["Sa", "Default Group", 0, ""], ["Sa1", "Default Sales", 0, ""], ["Sv", "VAT Control", 0, ""], ["Svo", "VAT Output Invoices/CN's", 0, ""], ["Svp", "VAT Output Receipts", 0, ""], ["Sz", "Computer Control", 0, ""], ["Szc", "Sales Carriage Charges", 0, "P&P"], ["Szd", "Sales Late Charges", 0, "LCG"]])
      assert changes.all(c, c.after.rows.all(r, r.va_t_this == 0 && r.va_t_last == 0 && r.va_t_year == 0 && r.va_v_this == "0.00" && r.va_v_last == "0.00" && r.va_v_year == "0.00"))
      into [{"enquiry defaults follow contract": changes.size() == 2}]
    }
  } because "At initial the legacy exporter also bypasses value-file creation; the task requires the port's sixteen matching value defaults immediately, with all totals zero. Only these explicitly contract-mandated writes are mapped; other changed stores remain compared normally."
}
```
