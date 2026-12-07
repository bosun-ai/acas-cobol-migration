# Decoding the legacy's seed through Parity

Run with the legacy self-proof's Parityfile (`proof/Parityfile`, `specs "..."` pointed here) with `state per step`
and the `record file` choices of `proof/Parityfile.port` in its `audit required` block: every seed file is moved away
and back, so the last step's `views.berkeley_db_state` and `views.cobol_record_file_state` hold each file's every
record, decoded. `python3 target/store.py seed REPORT target/seed-records.json` keeps those records (ledger.dat,
the General Ledger, is left out).

```parity
proof extract.seed {
  when m1 = store_missing(file = "delivery.dat")
  when m2 = store_missing(file = "purchled.dat")
  when m3 = store_missing(file = "salesled.dat")
  when m4 = store_missing(file = "stockctl.dat")
  when m5 = store_missing(file = "system.dat")
  when back = store_restore()
}
```
