//! Fixed-width invoice and sales-run printer records with COBOL line advancement.
use crate::{
    invoices::{amounts, customer_key, money},
    runtime::{self, Record, Result, integer, text},
    stock::{display_day, number},
};
use chrono::Utc;
use rusqlite::{Connection, types::Value as SqlValue};
use rust_decimal::Decimal;
use serde_json::Value;
use std::path::Path;

fn put(line: &mut [u8], start: usize, width: usize, value: &str) {
    let count = width.min(value.len()).min(line.len().saturating_sub(start));
    if count > 0 {
        line[start..start + count].copy_from_slice(&value.as_bytes()[..count]);
    }
}
fn numeric(value: Decimal, width: usize, blank_zero: bool, cr: bool) -> String {
    if blank_zero && value.is_zero() {
        return " ".repeat(width);
    }
    let raw = if cr {
        format!(
            "{}{}",
            money(value.abs()),
            if value.is_sign_negative() { "CR" } else { "  " }
        )
    } else {
        money(value)
    };
    format!("{raw:>width$}")
}
fn num(line: &mut [u8], start: usize, width: usize, value: Decimal, zero: bool, cr: bool) {
    put(line, start, width, &numeric(value, width, zero, cr));
}
struct Printer {
    bytes: Vec<u8>,
    width: usize,
    first: bool,
}
impl Printer {
    fn new(width: usize) -> Self {
        Self {
            bytes: Vec::new(),
            width,
            first: true,
        }
    }
    fn blank(&self) -> Vec<u8> {
        vec![b' '; self.width]
    }
    fn after(&mut self, line: &[u8], count: usize) {
        let extra = if self.first {
            count
        } else {
            count.saturating_sub(1)
        };
        self.bytes.extend(std::iter::repeat_n(b'\n', extra));
        self.bytes.extend_from_slice(line);
        self.bytes.push(b'\n');
        self.first = false;
    }
    fn page(&mut self, line: &[u8]) {
        self.bytes.push(12);
        self.bytes.extend_from_slice(line);
        self.bytes.push(b'\n');
        self.first = false;
    }
    fn string(&mut self, value: &str, count: usize) {
        let mut row = self.blank();
        put(&mut row, 0, self.width, value);
        self.after(&row, count);
    }
}
/// A whole print run retains heading state between invoices, as sl930 does.
pub struct InvoicePrinter {
    printer: Printer,
    first: bool,
    discount_heading: bool,
}
impl InvoicePrinter {
    /// Begin a print run while preserving inter-invoice heading state.
    pub fn new(_system: &Record) -> Self {
        Self {
            printer: Printer::new(102),
            first: true,
            discount_heading: true,
        }
    }
    /// Return the completed printer byte stream.
    pub fn finish(self) -> Vec<u8> {
        self.printer.bytes
    }
    /// Print each physical page; sl930 fills 25 lines but estimates pages using 15.
    pub fn invoice(
        &mut self,
        connection: &Connection,
        system: &Record,
        h: &Record,
        cust: &Record,
        rows: &[Record],
    ) -> Result<()> {
        let pages = if rows.len() <= 1 {
            1
        } else {
            (rows.len() - 1) / 15 + 1
        };
        let mut carry = (Decimal::ZERO, Decimal::ZERO);
        for (index, chunk) in rows.chunks(25).enumerate() {
            if index > 0 {
                let blank = self.printer.blank();
                self.printer.after(&blank, 13);
            }
            let advance = if (index + 1) * 25 < rows.len() {
                2
            } else {
                (pages * 25).saturating_sub(rows.len()) + 2
            };
            self.invoice_page(
                connection,
                system,
                h,
                cust,
                chunk,
                (index + 1, pages, advance, carry.0, carry.1),
            )?;
            carry.0 += chunk
                .iter()
                .map(|line| number(line, "il_net"))
                .sum::<Decimal>();
            carry.1 += chunk
                .iter()
                .map(|line| number(line, "il_vat"))
                .sum::<Decimal>();
        }
        if rows.is_empty() {
            self.invoice_page(
                connection,
                system,
                h,
                cust,
                rows,
                (1, 1, 27, Decimal::ZERO, Decimal::ZERO),
            )?;
        }
        Ok(())
    }
    fn invoice_page(
        &mut self,
        connection: &Connection,
        system: &Record,
        h: &Record,
        cust: &Record,
        rows: &[Record],
        page: (usize, usize, usize, Decimal, Decimal),
    ) -> Result<()> {
        let p = &mut self.printer;
        if !self.first {
            if p.bytes.last() == Some(&b'\n') {
                p.bytes.pop();
            }
            let blank = p.blank();
            p.page(&blank);
        }
        let typ = integer(h, "ih_type");
        let company = text(system, "sl_comp_head_pick") == "Y";
        if company {
            for field in [
                "usera",
                "address_1",
                "address_2",
                "address_3",
                "address_4",
                "post_code",
                "country",
            ] {
                let value = text(system, field);
                let mut row = p.blank();
                put(&mut row, 43 - value.len() / 2, value.len(), value);
                p.after(&row, 1);
            }
        }
        p.string(
            match typ {
                1 => "  Receipt",
                2 => "  Invoice",
                3 => "Credit Note",
                _ => "  Pro-Forma",
            },
            if company { 1 } else { 4 },
        );
        p.string(
            match typ {
                3 => "===========",
                4 => "  =========",
                _ => "  =======",
            },
            1,
        );
        let mut row = p.blank();
        if typ == 4 {
            put(&mut row, 37, 25, "This is not a VAT Invoice");
        }
        p.after(&row, 2);
        let mut row = p.blank();
        put(&mut row, 25, 7, "INVOICE");
        put(&mut row, 57, 11, &format!("Page {} of {}", page.0, page.1));
        put(&mut row, 69, 10, &display_day(integer(h, "ih_date")));
        put(&mut row, 80, 5, &Utc::now().format("%H:%M").to_string());
        p.after(&row, 1);
        let mut row = p.blank();
        put(&mut row, 72, 5, "Inv: ");
        put(&mut row, 77, 8, &format!("{:>8}", integer(h, "ih_invoice")));
        p.after(&row, 2);
        let delivery = if integer(cust, "delivery_tag") > 0 {
            runtime::one(
                connection,
                "SELECT * FROM delivery.delivery WHERE deliv_key_type='D' AND deliv_purchase_key=?",
                &[SqlValue::Text(customer_key(h))],
            )?
        } else {
            None
        };
        let delimiter = text(system, "sl_delim").chars().next().unwrap_or('\\');
        let address = format!(
            "{:<48}{:<48}",
            text(cust, "sales_addr1"),
            text(cust, "sales_addr2")
        );
        let address_lines = address.split(delimiter).collect::<Vec<_>>();
        let delivery_addr = delivery
            .as_ref()
            .map(|d| {
                format!(
                    "{:<48}{:<48}",
                    text(d, "deliv_addr1"),
                    text(d, "deliv_addr2")
                )
            })
            .unwrap_or_default();
        let delivery_lines = delivery_addr.split(delimiter).collect::<Vec<_>>();
        for index in 0..6 {
            let mut row = p.blank();
            put(
                &mut row,
                0,
                31,
                if index == 0 {
                    text(cust, "sales_name")
                } else {
                    address_lines.get(index - 1).unwrap_or(&"")
                }
                .trim_end(),
            );
            if let Some(d) = &delivery {
                put(
                    &mut row,
                    35,
                    30,
                    if index == 0 {
                        text(d, "deliv_name")
                    } else {
                        delivery_lines.get(index - 1).unwrap_or(&"")
                    }
                    .trim_end(),
                );
            }
            match index {
                2 => {
                    put(&mut row, 70, 7, "Order:");
                    put(&mut row, 77, 11, text(h, "ih_order"));
                }
                3 => {
                    put(&mut row, 70, 7, " Ref :");
                    put(&mut row, 77, 11, text(h, "ih_ref"));
                }
                4 => {
                    put(&mut row, 70, 7, " A/C :");
                    put(&mut row, 77, 7, &customer_key(h));
                }
                _ => {}
            }
            p.after(&row, 1);
        }
        let blank = p.blank();
        p.after(&blank, 2);
        let mut row = p.blank();
        put(&mut row, 0, 14, "Product Code");
        put(&mut row, 14, 30, "Item Description");
        put(&mut row, 44, 6, "   Qty");
        put(&mut row, 50, 10, "      Cost");
        if self.discount_heading {
            put(&mut row, 60, 7, "  Disc ");
        }
        put(&mut row, 67, 10, "      Net");
        put(&mut row, 77, 10, "      Vat");
        p.after(&row, 1);
        let mut net = page.3;
        let mut vat = page.4;
        for line in rows {
            let mut row = p.blank();
            put(&mut row, 0, 13, text(line, "il_product"));
            put(&mut row, 14, 30, text(line, "il_description"));
            let qty = integer(line, "il_qty");
            if qty != 0 {
                put(&mut row, 44, 6, &format!("{qty:>6}"));
            }
            num(&mut row, 50, 10, number(line, "il_unit"), true, false);
            num(&mut row, 60, 6, number(line, "il_discount"), true, false);
            self.discount_heading = !number(line, "il_discount").is_zero();
            if self.discount_heading {
                put(&mut row, 66, 1, "%");
            }
            num(&mut row, 67, 10, number(line, "il_net"), true, false);
            num(&mut row, 77, 10, number(line, "il_vat"), true, false);
            p.after(&row, 1);
            net += number(line, "il_net");
            vat += number(line, "il_vat");
        }
        let mut row = p.blank();
        put(&mut row, 0, 14, "Credit Terms: ");
        let days = integer(h, "ih_days");
        if days != 0 {
            put(&mut row, 14, 3, &format!("{days:>3}"));
        }
        num(&mut row, 65, 11, net, true, false);
        num(&mut row, 76, 11, vat, true, false);
        p.after(&row, page.2);
        if page.0 * 25 < integer(h, "ih_lines") as usize {
            self.first = false;
            return Ok(());
        }
        let mut row = p.blank();
        if !number(h, "ih_deduct_amt").is_zero() {
            put(&mut row, 41, 24, "Late Payment Surcharge");
            num(&mut row, 65, 11, number(h, "ih_deduct_amt"), true, false);
            num(&mut row, 76, 11, number(h, "ih_deduct_vat"), true, false);
        }
        p.after(&row, 1);
        let mut row = p.blank();
        if text(system, "extra_print") != "N" && !number(h, "ih_extra").is_zero() {
            put(&mut row, 41, 24, text(system, "extra_desc"));
            num(&mut row, 65, 11, number(h, "ih_extra"), true, false);
            num(&mut row, 76, 11, number(h, "ih_e_vat"), true, false);
        }
        p.after(&row, 1);
        let mut row = p.blank();
        num(&mut row, 65, 11, number(h, "ih_carriage"), true, false);
        num(&mut row, 76, 11, number(h, "ih_c_vat"), true, false);
        p.after(&row, 2);
        let mut row = p.blank();
        if integer(cust, "sales_credit") != 0 && !number(h, "ih_deduct_amt").is_zero() {
            put(&mut row, 14, 16, "Prompt pay time:");
            let days = integer(h, "ih_deduct_days");
            if days != 0 {
                put(&mut row, 30, 3, &format!("{days:>3}"));
            }
        }
        p.after(&row, 1);
        let (net, vat, gross) = amounts(h);
        let mut row = p.blank();
        num(
            &mut row,
            13,
            7,
            number(h, "ih_deduct_amt") + number(h, "ih_deduct_vat"),
            true,
            false,
        );
        num(&mut row, 65, 11, net, true, false);
        num(&mut row, 76, 11, vat, true, false);
        p.after(&row, 1);
        let mut row = p.blank();
        put(&mut row, 65, 11, "Total Due: ");
        num(&mut row, 76, 11, gross, false, false);
        p.after(&row, 2);
        let blank = p.blank();
        p.after(&blank, 5);
        self.first = false;
        Ok(())
    }
}
fn iso_display(value: &Value) -> String {
    value
        .as_str()
        .and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        .map(|d| d.format("%d/%m/%Y").to_string())
        .unwrap_or_default()
}
fn dec(value: &Value) -> Decimal {
    value
        .as_str()
        .unwrap_or("0")
        .parse()
        .unwrap_or(Decimal::ZERO)
}
fn proof_heading(p: &mut Printer, system: &Record, page: usize) {
    let mut row = p.blank();
    put(&mut row, 0, 49, "SL050 (3.01.10)");
    put(&mut row, 49, 75, "Unapplied Sales Transaction Report");
    put(&mut row, 124, 5, "Page ");
    put(&mut row, 129, 3, &format!("{page:>3}"));
    if page == 1 {
        p.after(&row, 1)
    } else {
        p.page(&row)
    };
    let mut row = p.blank();
    put(&mut row, 0, 49, text(system, "usera"));
    put(&mut row, 122, 10, &display_day(integer(system, "run_date")));
    p.after(&row, 1);
    let mut row = p.blank();
    put(
        &mut row,
        0,
        66,
        "  Number ---Date--- <------------Customer------------>  --Type--",
    );
    put(
        &mut row,
        75,
        57,
        "Goods                 <---Net-->  <---Vat-->  <--Gross->",
    );
    p.after(&row, 2);
    let blank = p.blank();
    p.after(&blank, 1);
}
/// Render the invoice proof and VAT reconciliation to prt-1.
pub fn proof(system: &Record, answer: &Value) -> Vec<u8> {
    let mut p = Printer::new(132);
    let mut page = 1;
    let mut count = 5;
    let limit = integer(system, "page_lines") as usize;
    proof_heading(&mut p, system, page);
    for entry in answer["entries"].as_array().into_iter().flatten() {
        if count > limit.saturating_sub(2) {
            page += 1;
            proof_heading(&mut p, system, page);
            count = 5;
        }
        let mut row = p.blank();
        put(
            &mut row,
            0,
            9,
            &format!("{:>8} ", entry["number"].as_i64().unwrap_or(0)),
        );
        put(&mut row, 9, 11, &iso_display(&entry["date"]));
        put(&mut row, 20, 8, entry["customer"].as_str().unwrap_or(""));
        put(&mut row, 28, 25, entry["name"].as_str().unwrap_or(""));
        put(&mut row, 58, 14, entry["type"].as_str().unwrap_or(""));
        num(&mut row, 72, 12, dec(&entry["goods"]), false, true);
        num(&mut row, 97, 12, dec(&entry["net"]), false, true);
        num(&mut row, 109, 12, dec(&entry["vat"]), false, true);
        num(&mut row, 121, 12, dec(&entry["gross"]), false, true);
        p.after(&row, 2);
        count += 2;
        for (index, a) in entry["analysis"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let mut row = p.blank();
            if index == 0 {
                put(&mut row, 46, 12, "Analysis");
                put(&mut row, 64, 8, "Value");
                put(&mut row, 86, 9, "Vat Code");
            }
            put(&mut row, 58, 6, a["code"].as_str().unwrap_or(""));
            num(&mut row, 72, 12, dec(&a["value"]), false, true);
            put(&mut row, 95, 1, &a["vat"].to_string());
            p.after(&row, 1);
            count += 1;
            if count > limit {
                page += 1;
                proof_heading(&mut p, system, page);
                count = 5;
            }
        }
        if count > limit.saturating_sub(4) {
            page += 1;
            proof_heading(&mut p, system, page);
            count = 5;
        }
        for (field, label) in [
            ("lateCharge", "Late Charge"),
            ("discount", "Discount"),
            ("carriage", "Carriage"),
            ("extra", text(system, "extra_desc")),
        ] {
            if entry.get(field).is_some() {
                let mut row = p.blank();
                put(&mut row, 46, 12, label);
                num(&mut row, 72, 12, dec(&entry[field]), false, true);
                if field != "lateCharge" {
                    put(&mut row, 95, 1, if field == "carriage" { "1" } else { "0" });
                }
                p.after(&row, 1);
                count += 1;
            }
        }
    }
    if count < limit.saturating_sub(16) {
        let blank = p.blank();
        p.after(&blank, 3);
    } else {
        page += 1;
        proof_heading(&mut p, system, page);
    }
    let mut row = p.blank();
    put(
        &mut row,
        36,
        78,
        "Goods    Discount  Prompt Pay    Carriage         Net         Vat       Gross",
    );
    p.after(&row, 2);
    let blank = p.blank();
    p.after(&blank, 1);
    for name in ["Receipts", "Invoices", "Credit Notes"] {
        let mut row = p.blank();
        put(&mut row, 7, 6, "Total");
        put(&mut row, 13, 18, name);
        for (index, field) in [
            "goods",
            "discount",
            "promptPay",
            "carriage",
            "net",
            "vat",
            "gross",
        ]
        .iter()
        .enumerate()
        {
            num(
                &mut row,
                31 + 12 * index,
                12,
                dec(&answer["totals"][name][field]),
                false,
                true,
            );
        }
        p.after(&row, 1);
    }
    p.string(
        "V.A.T. Reconciliation       Receipts       Invoices   Credit Notes",
        2,
    );
    let blank = p.blank();
    p.after(&blank, 1);
    for vat in answer["vat"].as_array().into_iter().flatten() {
        let mut row = p.blank();
        put(&mut row, 0, 9, "Vat Code");
        put(&mut row, 9, 1, &vat["code"].to_string());
        num(&mut row, 13, 5, dec(&vat["rate"]), false, false);
        put(&mut row, 18, 5, "%");
        num(&mut row, 23, 13, dec(&vat["receipts"]), false, true);
        num(&mut row, 36, 15, dec(&vat["invoices"]), false, true);
        num(&mut row, 51, 15, dec(&vat["creditNotes"]), false, true);
        p.after(&row, 1);
    }
    p.bytes
}
/// Render the sales posting report to prt-1.
pub fn posting(system: &Record, answer: &Value) -> Vec<u8> {
    let mut p = Printer::new(132);
    let mut row = p.blank();
    put(&mut row, 0, 54, "SL060 (3.01.14)");
    put(&mut row, 54, 70, "Invoice Posting Report");
    put(&mut row, 124, 5, "Page ");
    put(&mut row, 129, 3, "  1");
    p.first = false;
    p.after(&row, 1);
    let mut row = p.blank();
    put(&mut row, 0, 54, text(system, "usera"));
    put(&mut row, 122, 10, &display_day(integer(system, "run_date")));
    p.after(&row, 1);
    let mut row = p.blank();
    put(
        &mut row,
        0,
        64,
        " Number     Date    <------------Customer------------>   Type  ",
    );
    put(
        &mut row,
        64,
        68,
        " Old Balance  New Balance   Dedn     Net         Vat       Gross",
    );
    p.after(&row, 2);
    let blank = p.blank();
    p.after(&blank, 1);
    for entry in answer["entries"].as_array().into_iter().flatten() {
        let mut row = p.blank();
        put(
            &mut row,
            0,
            9,
            &format!("{:>8} ", entry["number"].as_i64().unwrap_or(0)),
        );
        put(&mut row, 9, 11, &iso_display(&entry["date"]));
        put(&mut row, 20, 9, entry["customer"].as_str().unwrap_or(""));
        put(&mut row, 29, 25, entry["name"].as_str().unwrap_or(""));
        put(&mut row, 56, 9, entry["type"].as_str().unwrap_or(""));
        for (field, start) in [
            ("oldBalance", 65),
            ("newBalance", 77),
            ("net", 96),
            ("vat", 108),
            ("gross", 120),
        ] {
            num(&mut row, start, 12, dec(&entry[field]), false, true);
        }
        p.after(&row, 1);
    }
    for (index, name) in ["Receipts", "Invoices", "Credit Notes"].iter().enumerate() {
        let mut row = p.blank();
        put(&mut row, 11, 14, "Total  Posted");
        put(&mut row, 25, 18, name);
        for (i, field) in ["net", "vat", "gross"].iter().enumerate() {
            num(
                &mut row,
                43 + i * 13,
                13,
                dec(&answer["totals"][name][field]),
                false,
                true,
            );
        }
        p.after(&row, if index == 0 { 3 } else { 2 });
    }
    let mut row = p.blank();
    put(&mut row, 0, 43, "           Total  Amount Late Deductions");
    num(
        &mut row,
        43,
        13,
        dec(&answer["totals"]["lateDeductions"]),
        false,
        true,
    );
    p.after(&row, 2);
    let mut row = p.blank();
    put(&mut row, 24, 32, "Un-Applied Credits C/F");
    p.after(&row, 3);
    p.bytes
}
/// Replace the report without exposing a partly written print job.
pub fn write(data: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let temp = data.join(format!(".{name}.tmp"));
    std::fs::write(&temp, bytes).map_err(runtime::Error::store)?;
    std::fs::rename(temp, data.join(name)).map_err(runtime::Error::store)?;
    Ok(())
}
