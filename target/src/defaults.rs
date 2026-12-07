//! Reusable sl070 first-use defaults for the stock menu and later sales modules.
use crate::runtime::{self, Record, Result, integer};
use rusqlite::Connection;
use std::path::Path;

/// Initialize the sixteen analysis/value codes before a stock operation, even if it later refuses.
/// The caller must first perform the system/operator checks. Existing value totals are preserved.
pub fn ensure_stock_defaults(connection: &Connection, data: &Path, system: &Record) -> Result<()> {
    if integer(system, "file_status__15") != 0 {
        return Ok(());
    }
    runtime::attach(connection, data, "analysis", true)?;
    runtime::attach(connection, data, "value", true)?;
    runtime::atomic(connection, || initialize(connection))
}

/// Populate attached analysis/value stores inside the caller's transaction.
/// Invoice entry uses this so its first-use records share the invoice commit.
pub fn initialize(connection: &Connection) -> Result<()> {
    let empty: bool =
        connection.query_row("SELECT NOT EXISTS(SELECT 1 FROM value.value)", [], |row| {
            row.get(0)
        })?;
    for (ledger, group, description, print) in [
        ("S", "v", "VAT Control", ""),
        ("P", "v", "VAT Control", ""),
        ("P", "vi", "VAT Input Invoices/CN's", ""),
        ("P", "vj", "VAT Input Receipts", ""),
        ("S", "z", "Computer Control", ""),
        ("P", "z", "Computer Control", ""),
        ("P", "za", "Purchase Carriage Charges", "P&P"),
        ("P", "zb", "Purchase Late Charges", "LCG"),
        ("S", "zc", "Sales Carriage Charges", "P&P"),
        ("S", "zd", "Sales Late Charges", "LCG"),
        ("S", "vo", "VAT Output Invoices/CN's", ""),
        ("S", "vp", "VAT Output Receipts", ""),
        ("P", "a", "Default Group", ""),
        ("P", "a1", "Default Purchases", ""),
        ("S", "a", "Default Group", ""),
        ("S", "a1", "Default Sales", ""),
    ] {
        let first = &group[..1];
        let second = &group[1..];
        let description: String = description.chars().take(24).collect();
        connection.execute("INSERT INTO analysis.analysis (pa_system,pa_first,pa_second,pa_gl,pa_desc,pa_print) VALUES (?1,?2,?3,0,?4,?5) ON CONFLICT(pa_system,pa_first,pa_second) DO NOTHING",
                [ledger,first,second,&description,print])?;
        connection.execute("INSERT INTO value.value (va_system,va_first,va_second,va_gl,va_desc,va_print,va_t_this,va_t_last,va_t_year,va_v_this,va_v_last,va_v_year) VALUES (?1,?2,?3,0,?4,?5,0,0,0,'0.00','0.00','0.00') ON CONFLICT(va_system,va_first,va_second) DO NOTHING",
                [ledger,first,second,&description,print])?;
    }
    connection.execute("UPDATE system SET file_status__15=1, file_status__13=CASE WHEN ?1 THEN 1 ELSE file_status__13 END WHERE slot=1",[empty])?;
    Ok(())
}
