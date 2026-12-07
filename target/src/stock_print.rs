//! Fixed-width, 132-column stock print records with COBOL line/page advancement.
use crate::{
    runtime::{Error, Record, Result, integer, text},
    stock::{display_day, number, trunc, year_totals},
};
use rust_decimal::Decimal;
use std::path::Path;

fn field(line: &mut [u8], start: usize, width: usize, value: &str) {
    let bytes = value.as_bytes();
    let count = width.min(bytes.len()).min(line.len().saturating_sub(start));
    if count > 0 {
        line[start..start + count].copy_from_slice(&bytes[..count]);
    }
}
fn blank() -> Vec<u8> {
    vec![b' '; 132]
}
fn line(value: &str) -> Vec<u8> {
    let mut out = blank();
    field(&mut out, 0, 132, value);
    out
}
fn numeric(value: Decimal, width: usize, places: usize, commas: usize, sign: bool) -> String {
    let value = trunc(value, places as u32);
    let raw = format!("{:.*}", places, value.abs());
    let mut parts = raw.split('.');
    let mut whole = parts.next().unwrap_or("0").to_string();
    for group in 1..=commas {
        let pos = whole.len().saturating_sub(group * 3 + group - 1);
        if pos == 0 {
            break;
        }
        whole.insert(pos, ',');
    }
    let mut out = whole;
    if places > 0 {
        out.push('.');
        out.push_str(parts.next().unwrap_or("00"));
    }
    if sign {
        out.push(if value.is_sign_negative() && !value.is_zero() {
            '-'
        } else {
            ' '
        });
    }
    if out.len() > width {
        out = out[out.len() - width..].into();
    }
    format!("{out:>width$}")
}
fn int(value: i64, width: usize) -> String {
    numeric(Decimal::from(value), width, 0, 0, false)
}
fn put_num(
    out: &mut [u8],
    start: usize,
    width: usize,
    value: Decimal,
    places: usize,
    commas: usize,
    sign: bool,
) {
    field(
        out,
        start,
        width,
        &numeric(value, width, places, commas, sign),
    );
}
struct Printer {
    bytes: Vec<u8>,
    page: usize,
    count: usize,
    limit: usize,
}
impl Printer {
    fn new(system: &Record) -> Self {
        Self {
            bytes: Vec::new(),
            page: 0,
            count: 99,
            limit: integer(system, "page_lines").max(8) as usize,
        }
    }
    fn record(&mut self, value: &[u8]) {
        self.bytes.extend_from_slice(value);
        self.bytes.push(b'\n');
    }
    fn after(&mut self, value: &[u8], lines: usize) {
        for _ in 1..lines {
            self.bytes.push(b'\n');
        }
        self.record(value);
    }
    fn top(&mut self, system: &Record, program: &str, title: &str, subtitle: &str, audit: bool) {
        self.page += 1;
        let mut first = blank();
        field(&mut first, 0, 16, program);
        field(&mut first, 55, 42, title);
        field(&mut first, 124, 5, "Page ");
        field(&mut first, 129, 3, &int(self.page as i64, 3));
        let mut second = blank();
        field(
            &mut second,
            0,
            if audit { 61 } else { 40 },
            text(system, "usera"),
        );
        field(
            &mut second,
            116,
            10,
            &display_day(integer(system, "run_date")),
        );
        field(
            &mut second,
            127,
            5,
            &chrono::Utc::now().format("%H:%M").to_string(),
        );
        if audit {
            field(&mut second, 61, 55, subtitle);
        } else {
            let pointer = subtitle.len() + 1;
            let start = (132 - pointer + 2) / 2;
            field(
                &mut second,
                start.saturating_sub(1),
                subtitle.len() + 1,
                subtitle,
            );
        }
        if self.page > 1 {
            self.bytes.push(12);
        }
        self.record(&first);
        self.record(&second);
        self.bytes.push(b'\n');
        self.count = 6;
    }
    fn finish(self, data: &Path) -> Result<()> {
        std::fs::write(data.join("prt-1"), self.bytes).map_err(Error::store)
    }
}
pub fn empty(data: &Path) -> Result<()> {
    std::fs::write(data.join("prt-1"), []).map_err(Error::store)
}

fn movement_heading(printer: &mut Printer, system: &Record, kind: &str, batch: bool) {
    let title = match kind {
        "add" => "Stock Addition Report",
        "deduct" => "Stock Deduction Report",
        "order" => "Stock Orders Update",
        _ => "Deductions Stock Audit Report",
    };
    let subtitle = if batch {
        format!("Batch {:3}", integer(system, "stk_audit_no"))
    } else {
        String::new()
    };
    printer.top(system, "ST020 (3.01.29)", title, &subtitle, true);
    if !batch {
        let mut change = blank();
        field(&mut change, 78, 9, "Change in");
        printer.record(&change);
    } else {
        printer.count -= 1;
    }
    let mut heading = blank();
    if kind != "order" {
        field(&mut heading, 0, 11, "Proc. Date");
    }
    field(
        &mut heading,
        11,
        57,
        "Stock Number  Description                         Qty    ",
    );
    if matches!(kind, "add" | "period") {
        field(&mut heading, 68, 5, "Price");
    } else if kind == "order" {
        field(&mut heading, 68, 5, "B'Qty");
    }
    if kind != "order" {
        field(&mut heading, 73, 19, "    Stock Value    ");
    }
    field(
        &mut heading,
        92,
        39,
        match kind {
            "add" => "Order Date    Date Due     Order Status",
            "order" => "Order Date    Date Due",
            "period" => "Source/Inv.no.",
            _ => "",
        },
    );
    printer.record(&heading);
    printer.record(&blank());
}
fn movement_line(row: &Record, audit: &Record, kind: &str) -> Vec<u8> {
    let mut out = blank();
    if kind != "order" {
        field(&mut out, 0, 11, text(audit, "audit_process_date"));
    }
    field(&mut out, 11, 14, text(row, "stock_key"));
    field(&mut out, 25, 32, text(row, "stock_desc"));
    put_num(
        &mut out,
        57,
        8,
        Decimal::from(integer(audit, "audit_transaction_qty")),
        0,
        0,
        true,
    );
    if kind == "add" {
        put_num(
            &mut out,
            65,
            11,
            number(audit, "audit_unit_cost"),
            2,
            0,
            true,
        );
    } else if kind == "order" {
        field(
            &mut out,
            65,
            11,
            &format!("  {}   ", int(integer(row, "stock_back_ordered"), 6)),
        );
    }
    if kind != "order" {
        put_num(
            &mut out,
            76,
            13,
            number(audit, "audit_stock_value_change"),
            2,
            1,
            true,
        );
    }
    if kind == "add" || kind == "order" {
        field(
            &mut out,
            92,
            13,
            &display_day(integer(row, "stock_order_date")),
        );
        field(
            &mut out,
            105,
            13,
            &display_day(integer(row, "stock_order_due")),
        );
        if kind == "add" && integer(row, "stock_order_due") != 0 {
            let delta = crate::stock::date_number(
                crate::stock::iso_day(integer(row, "stock_order_due"))
                    .as_str()
                    .unwrap_or(""),
            )
            .unwrap_or(0);
            let proc =
                chrono::NaiveDate::parse_from_str(text(audit, "audit_process_date"), "%d/%m/%Y")
                    .ok()
                    .and_then(|d| crate::stock::date_number(&d.format("%Y-%m-%d").to_string()))
                    .unwrap_or(0);
            let late = proc - delta;
            if late != 0 {
                field(&mut out, 118, 3, &int(late.abs(), 3));
                field(
                    &mut out,
                    121,
                    10,
                    if late > 0 {
                        " Days Late"
                    } else {
                        " Days Early"
                    },
                );
            }
        }
    }
    out
}
/// Print the transaction receipt left by additions, deductions and orders.
pub fn movement(
    data: &Path,
    system: &Record,
    row: &Record,
    audit: &Record,
    kind: &str,
) -> Result<()> {
    let mut printer = Printer::new(system);
    movement_heading(&mut printer, system, kind, false);
    printer.record(&movement_line(row, audit, kind));
    printer.finish(data)
}
/// Print the deductions audit run, the final prt-1 produced by period end.
pub fn period(
    data: &Path,
    system: &Record,
    rows: &[Record],
    add: Decimal,
    ded: Decimal,
) -> Result<()> {
    let mut printer = Printer::new(system);
    for audit in rows
        .iter()
        .filter(|r| matches!(integer(r, "audit_type"), 2 | 3 | 5))
    {
        if printer.count > printer.limit {
            movement_heading(&mut printer, system, "period", true);
        }
        let mut row = Record::new();
        row.insert("stock_key".into(), audit["audit_stock_key"].clone());
        row.insert("stock_desc".into(), audit["audit_desc"].clone());
        let mut out = movement_line(&row, audit, "deduct");
        let kind = integer(audit, "audit_type");
        if kind == 3 {
            field(
                &mut out,
                92,
                39,
                &format!("Invoicing/{:08}", integer(audit, "audit_invoice_po")),
            );
        } else if kind == 5 {
            field(
                &mut out,
                92,
                39,
                &format!(
                    "Credit note/{:08} for {:08}",
                    integer(audit, "audit_invoice_po"),
                    integer(audit, "audit_cr_for_invoice")
                ),
            );
        }
        printer.record(&out);
        printer.count += 1;
    }
    // COBOL's totals call tests the remaining space, then the heading routine tests page-full again.
    if printer.count > printer.limit {
        movement_heading(&mut printer, system, "period", true);
    }
    for (index, label, value) in [
        (0, " Total Additions   ", add),
        (1, " Total Deductions  ", ded),
        (3, " Total Changes     ", add + ded),
    ] {
        if index == 3 {
            let mut rule = blank();
            field(&mut rule, 74, 15, "-------------- ");
            printer.record(&rule);
        }
        let mut out = blank();
        field(&mut out, 55, 19, label);
        put_num(&mut out, 74, 14, value, 2, 2, false);
        printer.after(&out, if index == 0 { 3 } else { 1 });
    }
    let mut rule = blank();
    field(&mut rule, 74, 15, "============== ");
    printer.record(&rule);
    printer.finish(data)
}

pub fn reorder_flag(row: &Record) -> &'static str {
    if text(row, "stock_services_flag") == "Y" {
        ""
    } else if integer(row, "stock_held") < integer(row, "stock_reorder_pnt") {
        "U"
    } else if integer(row, "stock_held") == 0 {
        "0"
    } else {
        ""
    }
}
fn subtitle(kind: &str, input: &Record) -> String {
    let from = text(input, "fromStockNumber").to_ascii_uppercase();
    let to = text(input, "toStockNumber").to_ascii_uppercase();
    let low = text(input, "fromAbbrev").to_ascii_uppercase();
    let high = text(input, "toAbbrev").to_ascii_uppercase();
    let partial = !from.is_empty() || !to.is_empty() || !low.is_empty() || !high.is_empty();
    let selection = text(input, "selection");
    let prefix = if kind == "valuation" {
        ""
    } else if kind == "reorder" {
        match selection {
            "understocked" => "Understocked ",
            "out-of-stock" => "Not in Stock ",
            "on-order" => "On Order ",
            _ => "All ",
        }
    } else {
        match selection {
            "current-period" => "Active in Current Month ",
            "to-date" => "Active in Year To Date To Date ",
            _ => "All ",
        }
    };
    if !partial {
        return if kind == "valuation" {
            "All Items".into()
        } else {
            format!("{prefix}Items")
        };
    }
    let range = if !from.is_empty() || !to.is_empty() {
        format!(
            "{} through {}",
            if from.is_empty() {
                "Start".into()
            } else {
                format!("{from:<13}")
            },
            if to.is_empty() {
                "End".into()
            } else {
                format!("{to:<13}")
            }
        )
    } else {
        format!(
            "{} through {}",
            if low.is_empty() { "Start" } else { &low },
            if high.is_empty() {
                "End".into()
            } else {
                format!("{high}{}", "z".repeat(7 - high.len()))
            }
        )
    };
    format!("{prefix}Items ranging from {range}")
}
fn report_heading(printer: &mut Printer, system: &Record, kind: &str, input: &Record) {
    let title = match kind {
        "valuation" => "Stock Valuation Report",
        "reorder" => "Stock Re-Order Report",
        _ => "Stock Activity Report",
    };
    printer.top(
        system,
        "ST030 (3.01.22)",
        title,
        &subtitle(kind, input),
        false,
    );
    let (first, second) = match kind {
        "valuation" => (
            "<------- Stock ------>                                      Average       Replace     Stock             Value in    Retail",
            "Abrev    Number         Description                           Cost          Cost        Qty             Stockroom    Price ",
        ),
        "reorder" => (
            "<------ Stock ------>                                     Supp    Stock < ReOrder >  Unit     On   <------- Date ------>    Bk   WIP",
            "Abrev     Number     Flg Description                      Number   Qty    Pnt   Qty  Cost    Order  Ordered      Due       Ord   Qty",
        ),
        _ => (
            "<------ Stock ------>                                  Current  Retail   Average      Stock   <- Current Month -><- Year to Date -->",
            "Abrev     Number      Description                       Stock   Price      Cost       Value      Add   Ded    Net   Add   Ded    Net",
        ),
    };
    printer.record(&line(first));
    printer.record(&line(second));
    printer.record(&blank());
}
fn report_line(row: &Record, kind: &str, input: &Record) -> Vec<u8> {
    let mut out = blank();
    if kind == "valuation" {
        field(&mut out, 0, 9, text(row, "stock_abrev_key"));
        field(&mut out, 9, 15, text(row, "stock_key"));
        field(&mut out, 24, 33, text(row, "stock_desc"));
        let mut cost = numeric(number(row, "stock_cost"), 14, 4, 1, false);
        if cost.ends_with("00") {
            cost.replace_range(12..14, "  ");
        }
        field(&mut out, 57, 14, &cost);
        put_num(
            &mut out,
            71,
            12,
            number(row, "stock_last_actual_cost"),
            2,
            1,
            false,
        );
        field(&mut out, 83, 8, &int(integer(row, "stock_held"), 8));
        put_num(&mut out, 99, 14, number(row, "stock_value"), 2, 2, false);
        put_num(&mut out, 113, 12, number(row, "stock_retail"), 2, 1, false);
    } else if kind == "reorder" {
        field(&mut out, 0, 8, text(row, "stock_abrev_key"));
        field(&mut out, 8, 14, text(row, "stock_key"));
        field(&mut out, 22, 1, reorder_flag(row));
        field(&mut out, 25, 33, text(row, "stock_desc"));
        field(&mut out, 58, 7, text(row, "stock_supplier_p1"));
        for (start, col) in [
            (65, "stock_held"),
            (71, "stock_reorder_pnt"),
            (77, "stock_std_reorder"),
            (92, "stock_on_order"),
            (120, "stock_back_ordered"),
        ] {
            field(&mut out, start, 6, &int(integer(row, col), 6));
        }
        put_num(&mut out, 83, 9, number(row, "stock_cost"), 2, 0, false);
        field(
            &mut out,
            99,
            11,
            &display_day(integer(row, "stock_order_date")),
        );
        field(
            &mut out,
            110,
            10,
            &display_day(integer(row, "stock_order_due")),
        );
    } else {
        field(&mut out, 0, 8, text(row, "stock_abrev_key"));
        field(&mut out, 8, 14, text(row, "stock_key"));
        field(&mut out, 22, 33, text(row, "stock_desc"));
        put_num(
            &mut out,
            55,
            7,
            Decimal::from(integer(row, "stock_held")),
            0,
            1,
            false,
        );
        put_num(&mut out, 62, 10, number(row, "stock_retail"), 2, 1, false);
        put_num(&mut out, 72, 10, number(row, "stock_cost"), 2, 1, false);
        put_num(&mut out, 82, 12, number(row, "stock_value"), 2, 1, false);
        let partial = ["fromStockNumber", "toStockNumber", "fromAbbrev", "toAbbrev"]
            .iter()
            .any(|f| !text(input, f).is_empty());
        let sel = text(input, "selection");
        let (ya, yd) = if (sel.is_empty() || sel == "all") && !partial {
            (0, 0)
        } else {
            year_totals(row)
        };
        let adds = integer(row, "stock_adds");
        let deds = integer(row, "stock_deducts");
        for (start, width, value, sign) in [
            (94, 6, adds, false),
            (100, 6, deds, false),
            (106, 7, adds - deds, true),
            (113, 6, ya, false),
            (119, 6, yd, false),
            (125, 7, ya - yd, true),
        ] {
            put_num(&mut out, start, width, Decimal::from(value), 0, 0, sign);
        }
    }
    out
}
/// Render stock report records, including totals and page breaks.
pub fn report(
    data: &Path,
    system: &Record,
    kind: &str,
    input: &Record,
    rows: &[Record],
) -> Result<()> {
    let mut printer = Printer::new(system);
    let mut total = Decimal::ZERO;
    for row in rows {
        if printer.count > printer.limit {
            report_heading(&mut printer, system, kind, input);
        }
        printer.record(&report_line(row, kind, input));
        printer.count += 1;
        total += number(row, "stock_value");
    }
    if kind == "valuation" {
        if printer.count > printer.limit {
            report_heading(&mut printer, system, kind, input);
        }
        let mut over = blank();
        field(&mut over, 99, 14, "--------------");
        printer.after(&over, 2);
        let mut out = blank();
        field(&mut out, 86, 13, "Total Value: ");
        put_num(&mut out, 99, 14, total, 2, 2, false);
        printer.record(&out);
        field(&mut over, 99, 14, "==============");
        printer.record(&over);
    }
    printer.finish(data)
}
