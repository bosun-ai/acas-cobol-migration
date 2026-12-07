//! COBOL printer advancement and fixed-width cash report records.
use crate::{
    cash,
    invoices::money,
    runtime::{Record, Result, integer, text},
    stock::{display_day, number},
};
use rusqlite::Connection;
use rust_decimal::Decimal;
use serde_json::Value;

pub fn put(row: &mut [u8], start: usize, width: usize, value: &str) {
    let count = width.min(value.len()).min(row.len().saturating_sub(start));
    if count > 0 {
        row[start..start + count].copy_from_slice(&value.as_bytes()[..count]);
    }
}
pub fn num(row: &mut [u8], start: usize, width: usize, value: Decimal, blank: bool, cr: bool) {
    if blank && value.is_zero() {
        return;
    }
    // Numeric edited receiving fields retain only the low-order picture digits.
    let digits = width.saturating_sub(if cr { 5 } else { 3 });
    let value = value % Decimal::from(10i64.pow(digits as u32));
    let raw = format!(
        "{}{}",
        money(value.abs()),
        if cr {
            if value.is_sign_negative() { "CR" } else { "  " }
        } else {
            ""
        }
    );
    put(row, start, width, &format!("{raw:>width$}"));
}
pub fn dec(v: &Value) -> Decimal {
    v.as_str().unwrap_or("0").parse().unwrap_or_default()
}
pub struct Printer {
    pub bytes: Vec<u8>,
    pub first: bool,
}
impl Printer {
    pub fn new() -> Self {
        Self {
            bytes: Vec::new(),
            first: true,
        }
    }
    pub fn blank(&self) -> Vec<u8> {
        vec![b' '; 132]
    }
    pub fn after(&mut self, row: &[u8], count: usize) {
        self.bytes.extend(std::iter::repeat_n(
            b'\n',
            if self.first {
                count
            } else {
                count.saturating_sub(1)
            },
        ));
        self.bytes.extend_from_slice(row);
        self.bytes.push(b'\n');
        self.first = false;
    }
    pub fn page(&mut self, row: &[u8]) {
        if self.bytes.last() == Some(&b'\n') {
            self.bytes.pop();
        }
        self.bytes.push(12);
        self.bytes.extend_from_slice(row);
        self.bytes.push(b'\n');
        self.first = false;
    }
    pub fn string(&mut self, value: &str, count: usize) {
        let mut row = self.blank();
        put(&mut row, 0, 132, value);
        self.after(&row, count);
    }
}
fn heading(p: &mut Printer, s: &Record, page: i64, proof: bool) {
    let mut row = p.blank();
    put(
        &mut row,
        0,
        48,
        if proof {
            "SL095 (3.01.07)"
        } else {
            "SL100 (3.01.12)"
        },
    );
    put(
        &mut row,
        if proof { 48 } else { 56 },
        76,
        if proof {
            "Payment And Journal Proof Report"
        } else {
            "Cash Posting Report"
        },
    );
    put(&mut row, 124, 5, "Page ");
    put(&mut row, 129, 3, &format!("{page:>3}"));
    if page == 1 {
        p.first = false;
        p.after(&row, 1);
    } else {
        p.page(&row);
    }
    let mut row = p.blank();
    put(&mut row, 0, 56, text(s, "usera"));
    put(&mut row, 122, 10, &display_day(integer(s, "run_date")));
    p.after(&row, 1);
    if proof {
        p.string("  Batch  Tp  Pay Date  <-------------Customer------------->    Value    Approp.    Ded'n    <--------Payment Appropriation--------->",3);
        p.string("                       A/C               Name                                               Invoice   Date      Approp.     Balance ",1);
    } else {
        p.string(" Number   ---Date--  <------------Customer------------>  --Type--   Old Balance    New Balance    Payment   Deduction   Apportioned",2);
        p.string("", 1);
    }
}
/// Render all proof records, including blank fields omitted by the legacy JSON parser.
pub fn proof(c: &Connection, s: &Record, answer: &Value) -> Result<Vec<u8>> {
    let mut p = Printer::new();
    let mut page = 1;
    let mut count = 6;
    let limit = integer(s, "page_lines");
    heading(&mut p, s, page, true);
    let mut saved = String::new();
    let mut approp = Decimal::ZERO;
    for oi in cash::items(c, "oi_b_nos,oi_b_item,oi_type DESC,oi_date,oi_invoice")? {
        let typ = integer(&oi, "oi_type");
        if matches!(typ, 1 | 3) || (integer(&oi, "oi_b_nos") == 0 && integer(&oi, "oi_b_item") == 0)
        {
            continue;
        }
        let mut row = p.blank();
        if matches!(typ, 5 | 6) && integer(&oi, "oi_status") == 0 {
            saved = cash::key(&oi);
            approp = number(&oi, "oi_net");
            let cust = cash::customer(c, &saved)?;
            put(&mut row, 0, 5, &format!("{:>5}", integer(&oi, "oi_b_nos")));
            put(&mut row, 5, 1, "/");
            put(
                &mut row,
                6,
                4,
                &format!("{:03} ", integer(&oi, "oi_b_item")),
            );
            put(&mut row, 10, 2, if typ == 6 { "J" } else { "P" });
            put(&mut row, 12, 11, &display_day(integer(&oi, "oi_date")));
            put(&mut row, 23, 8, &saved);
            put(&mut row, 31, 29, text(&cust, "sales_name"));
            num(
                &mut row,
                60,
                9,
                number(&oi, "oi_paid") % Decimal::from(1_000_000),
                true,
                false,
            );
            num(&mut row, 71, 9, approp, true, false);
            num(&mut row, 82, 7, number(&oi, "oi_deduct_amt"), true, false);
            if count > limit {
                page += 1;
                heading(&mut p, s, page, true);
                count = 6;
            }
            p.after(&row, 2);
            count += 2;
        } else if typ == 2 && cash::key(&oi) == saved && !number(&oi, "oi_paid").is_zero() {
            put(
                &mut row,
                91,
                9,
                &format!("{:>8} ", integer(&oi, "oi_invoice")),
            );
            put(&mut row, 100, 10, &display_day(integer(&oi, "oi_date")));
            num(
                &mut row,
                110,
                9,
                number(&oi, "oi_paid").min(approp),
                true,
                false,
            );
            num(
                &mut row,
                119,
                13,
                cash::total(&oi) - number(&oi, "oi_paid"),
                true,
                true,
            );
            p.after(&row, 1);
            count += 1;
            if count > limit {
                page += 1;
                heading(&mut p, s, page, true);
                count = 6;
            }
        }
    }
    if count > limit - 8 {
        page += 1;
        heading(&mut p, s, page, true);
    }
    for (index, section) in ["payments", "journals"].iter().enumerate() {
        let mut row = p.blank();
        put(
            &mut row,
            30,
            14,
            if index == 0 {
                "Payment Totals"
            } else {
                "Journal Totals"
            },
        );
        p.after(&row, if index == 0 { 4 } else { 2 });
        let mut row = p.blank();
        put(&mut row, 30, 14, "**************");
        p.after(&row, 1);
        for (i, label) in [
            "Payments",
            "Appropriations",
            "Unapplied Cash",
            "Deductions Taken",
        ]
        .iter()
        .enumerate()
        {
            let mut row = p.blank();
            put(&mut row, 23, 17, label);
            num(
                &mut row,
                40,
                10,
                dec(&answer["totals"][section][label]),
                false,
                false,
            );
            p.after(
                &row,
                if i == 0 {
                    3
                } else if i == 3 {
                    2
                } else {
                    1
                },
            );
        }
    }
    Ok(p.bytes)
}
/// Render the cash posting report.
pub fn posting(s: &Record, answer: &Value) -> Vec<u8> {
    let mut p = Printer::new();
    let mut page = 1;
    let mut count = 5;
    heading(&mut p, s, page, false);
    for entry in answer["entries"].as_array().into_iter().flatten() {
        let mut row = p.blank();
        let batch = entry["batch"].as_str().unwrap_or("");
        put(&mut row, 0, 10, &format!("{batch:>9} "));
        put(&mut row, 10, 11, &iso_display(&entry["date"]));
        put(&mut row, 21, 8, entry["customer"].as_str().unwrap_or(""));
        put(&mut row, 29, 25, entry["name"].as_str().unwrap_or(""));
        put(&mut row, 58, 11, entry["type"].as_str().unwrap_or(""));
        num(&mut row, 69, 11, dec(&entry["oldBalance"]), false, true);
        num(&mut row, 83, 11, dec(&entry["newBalance"]), false, true);
        num(&mut row, 96, 9, dec(&entry["payment"]), false, false);
        num(&mut row, 108, 9, dec(&entry["deduction"]), false, false);
        num(&mut row, 122, 9, dec(&entry["apportioned"]), false, false);
        p.after(&row, 1);
        count += 1;
        if count > integer(s, "page_lines") {
            page += 1;
            heading(&mut p, s, page, false);
            count = 5;
        }
    }
    for (index, section) in ["payments", "journals"].iter().enumerate() {
        let mut row = p.blank();
        put(
            &mut row,
            29,
            25,
            if index == 0 {
                "Payment Totals"
            } else {
                "Journal Totals"
            },
        );
        for (field, start) in [("payment", 96), ("deduction", 108), ("apportioned", 122)] {
            num(
                &mut row,
                start,
                9,
                dec(&answer["totals"][section][field]),
                false,
                false,
            );
        }
        p.after(&row, if index == 0 { 3 } else { 2 });
    }
    p.bytes
}
pub fn iso_display(v: &Value) -> String {
    let date = v.as_str().unwrap_or("");
    if date.len() == 10 {
        format!("{}/{}/{}", &date[8..], &date[5..7], &date[..4])
    } else {
        String::new()
    }
}
