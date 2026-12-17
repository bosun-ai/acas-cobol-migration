//! Cash allocation, proof, atomic posting, statements and current-item debtor ageing.
use crate::{
    customers::from_days,
    invoices,
    store::{self, Error, Record, Stores, number, text},
};
use chrono::NaiveDate;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::path::Path;

type Result<T> = std::result::Result<T, Error>;
fn put(record: &mut Record, field: &str, value: impl Into<Value>) {
    record.insert(field.into(), value.into());
}
fn cents(record: &Record, field: &str) -> i64 {
    parse(text(record, field)).unwrap_or(0)
}
fn parse(value: &str) -> Option<i64> {
    let value = value.trim();
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    if fraction.len() > 2 || !fraction.bytes().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let sign = if whole.starts_with('-') { -1 } else { 1 };
    Some(
        whole.parse::<i64>().ok()? * 100
            + sign * fraction.parse::<i64>().unwrap_or(0) * 10_i64.pow((2 - fraction.len()) as u32),
    )
}
fn money(value: i64) -> String {
    format!(
        "{}{}.{:02}",
        if value < 0 { "-" } else { "" },
        value.abs() / 100,
        value.abs() % 100
    )
}
fn change(record: &mut Record, field: &str, delta: i64) {
    let value = cents(record, field) + delta;
    put(record, field, money(value));
}
fn fields(body: &Value, allowed: &[&str]) -> Result<()> {
    if body
        .as_object()
        .is_none_or(|object| object.keys().any(|key| !allowed.contains(&key.as_str())))
    {
        return Err(Error::validation());
    }
    Ok(())
}
fn input_text(body: &Value, field: &str, default: &str, width: usize) -> Result<String> {
    let value = match body.get(field) {
        None => default,
        Some(Value::Null) => "",
        Some(Value::String(value)) => value,
        _ => return Err(Error::validation()),
    };
    if value.len() > width || !value.bytes().all(|ch| (32..127).contains(&ch)) {
        return Err(Error::validation());
    }
    Ok(value.to_owned())
}
fn input_money(value: Option<&Value>) -> Result<i64> {
    let raw = match value {
        None | Some(Value::Null) => "0.00".to_string(),
        Some(Value::String(value)) => value.clone(),
        _ => return Err(Error::validation()),
    };
    let whole = raw.split('.').next().unwrap_or("");
    if whole.len() > 7
        || whole.is_empty()
        || raw.ends_with('.')
        || !whole.bytes().all(|ch| ch.is_ascii_digit())
    {
        return Err(Error::validation());
    }
    parse(&raw).ok_or_else(Error::validation)
}
fn boolean(body: &Value, field: &str, default: bool) -> Result<bool> {
    match body.get(field) {
        None => Ok(default),
        Some(Value::Null) => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        _ => Err(Error::validation()),
    }
}
fn one(connection: &Connection, sql: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Record> {
    store::rows(connection, sql, args)?
        .into_iter()
        .next()
        .ok_or_else(|| Error::refusal("STORE_ERROR", "Missing record"))
}
fn system(connection: &Connection) -> Result<Record> {
    one(connection, "SELECT * FROM system WHERE slot=1", &[])
}
fn iso(day: i64) -> String {
    from_days(day).format("%Y-%m-%d").to_string()
}
fn uk(day: i64) -> String {
    from_days(day).format("%d/%m/%Y").to_string()
}
fn customer(item: &Record) -> String {
    format!("{}{}", text(item, "oi_nos"), number(item, "oi_check"))
}
fn batch(item: &Record) -> String {
    format!(
        "{}/{:03}",
        number(item, "oi_b_nos"),
        number(item, "oi_b_item")
    )
}
fn net(item: &Record) -> i64 {
    [
        "oi_net",
        "oi_extra",
        "oi_carriage",
        "oi_vat",
        "oi_c_vat",
        "oi_e_vat",
        "oi_discount",
    ]
    .iter()
    .map(|field| cents(item, field))
    .sum()
}
fn total(item: &Record) -> i64 {
    net(item) + cents(item, "oi_deduct_amt") + cents(item, "oi_deduct_vat")
}
fn ready(sys: &Record) -> Result<()> {
    if number(sys, "file_status__19") != 1 {
        Err(Error::refusal(
            "T-019",
            "T-019 **Sales Transactions Not Posted** / S-015 Press Return To Continue",
        ))
    } else {
        Ok(())
    }
}
fn check_start(data: &Path, action: &str) -> Result<()> {
    let stores = Stores::open(data, &[("system", true)])?;
    let sys = system(&stores.connection)?;
    match action {
        "aged" if number(&sys, "s_flag_p") == 1 => {
            return Err(Error::refusal(
                "W-024",
                "W-024 **Payments Proofed Not Posted** / S-015 Press Return To Continue",
            ));
        }
        "entry" if number(&sys, "s_flag_i") == 1 => {
            return Err(Error::refusal(
                "T-028",
                "T-028 Invoices Not Posted; Payment Entry Not Allowed / S-015 Press Return To Continue",
            ));
        }
        "proof" if number(&sys, "s_flag_p") == 0 => {
            return Err(Error::refusal(
                "T-030",
                "T-030 **No Payments To Correct/Proof/Post** / S-015 Press Return To Continue",
            ));
        }
        "post" if number(&sys, "s_flag_p") != 2 => {
            return Err(Error::refusal(
                "T-011",
                "T-011 **Payments Not Proofed** / S-015 Press Return To Continue",
            ));
        }
        "entry" | "statement" | "aged" => ready(&sys)?,
        _ => {}
    }
    stores.finish()
}

/// Enter one payment, reserving invoice appropriations until the posting run.
pub fn enter(data: &Path, body: &Value) -> Result<Value> {
    fields(
        body,
        &[
            "customer",
            "amount",
            "date",
            "allocations",
            "takeDeduction",
            "useUnapplied",
        ],
    )?;
    let typed = input_text(body, "customer", "", 7)?;
    let code = typed.to_ascii_uppercase();
    let value = input_money(body.get("amount"))?;
    let take = boolean(body, "takeDeduction", true)?;
    let use_unapplied = boolean(body, "useUnapplied", false)?;
    let allocations = match body.get("allocations") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| input_money(Some(value)))
            .collect::<Result<Vec<_>>>()?,
        _ => return Err(Error::validation()),
    };
    check_start(data, "entry")?;
    let stores = Stores::open(
        data,
        &[("system", true), ("salesled", true), ("openitm3", true)],
    )?;
    let connection = &stores.connection;
    let mut sys = system(connection)?;
    let day = if body.get("date").is_some() {
        let raw = input_text(body, "date", "", 10)?;
        let date = match NaiveDate::parse_from_str(&raw, "%Y-%m-%d") {
            Ok(date) if date >= NaiveDate::from_ymd_opt(1601, 1, 1).unwrap() => date,
            Ok(_) => return refused_entry(stores, sys, "INVALID_DATE"),
            Err(_) => return refused_entry(stores, sys, "INVALID_DATE"),
        };
        date.signed_duration_since(NaiveDate::from_ymd_opt(1600, 12, 31).unwrap())
            .num_days()
    } else {
        number(&sys, "run_date")
    };
    let account = store::rows(
        connection,
        "SELECT * FROM salesled WHERE sales_key=?",
        &[&code],
    )?
    .into_iter()
    .next();
    let Some(mut account) = account else {
        return refused_entry(stores, sys, "CUSTOMER_NOT_FOUND");
    };
    if value == 0 {
        return refused_entry(stores, sys, "ZERO_PAYMENT");
    }
    let journal = use_unapplied && cents(&account, "sales_unapplied") != 0;
    if journal && value > cents(&account, "sales_unapplied") {
        return Err(Error::refusal("PAYMENT_TOO_HIGH", "Payment Too High"));
    }
    if journal {
        change(&mut account, "sales_unapplied", -value);
        store::insert(connection, "salesled", &account)?;
    }
    let batch_no = number(&sys, "first_sl_batch").max(1);
    let before = cents(&account, "sales_current");
    let mut appropriated = 0;
    let mut deducted = 0;
    let mut result = Vec::new();
    let mut inherited_clear = 0;
    let mut allocation_index = 0;
    let items = store::rows(
        connection,
        "SELECT * FROM openitm3 WHERE oi_nos || CAST(oi_check AS TEXT) >= ? ORDER BY oi_nos,oi_check,oi_invoice",
        &[&code],
    )?;
    for mut item in items {
        inherited_clear = number(&item, "oi_date_cleared");
        if number(&item, "oi_type") != 2 {
            continue;
        }
        if customer(&item) != code {
            break;
        }
        if number(&item, "oi_b_nos") != 0 {
            continue;
        }
        let invoice_net = net(&item);
        let deduction = cents(&item, "oi_deduct_amt") + cents(&item, "oi_deduct_vat");
        let paid_before = cents(&item, "oi_paid");
        if invoice_net + deduction == paid_before && number(&item, "oi_status") == 0 {
            put(&mut item, "oi_status", 1);
            put(&mut item, "oi_date_cleared", day);
            store::insert(connection, "openitm3", &item)?;
            continue;
        }
        if invoice_net + deduction <= paid_before {
            continue;
        }
        let early = number(&item, "oi_date") + 1 + number(&item, "oi_deduct_days") > day;
        let outstanding = invoice_net + if early { 0 } else { deduction } - paid_before;
        let offered = if outstanding > value {
            value - appropriated
        } else {
            outstanding
        };
        let paid = allocations
            .get(allocation_index)
            .copied()
            .unwrap_or(offered);
        allocation_index += 1;
        if paid > 0 && (appropriated + paid > value || paid > invoice_net + deduction - paid_before)
        {
            return Err(Error::refusal("PAYMENT_TOO_HIGH", "Payment Too High"));
        }
        result.push(json!({"invoice":number(&item,"oi_invoice"),"date":iso(number(&item,"oi_date")),"outstanding":money(outstanding),"deductible":money(if early {deduction}else{0}),"paid":money(paid),"note":null}));
        if paid != 0 {
            appropriated = (appropriated + paid) % 100_000_000;
            put(&mut item, "oi_b_nos", batch_no);
            put(&mut item, "oi_b_item", 1);
            if paid == outstanding || (paid == invoice_net - paid_before && take) {
                put(&mut item, "oi_status", 1);
                put(&mut item, "oi_date_cleared", day);
                if early || paid != outstanding {
                    put(&mut item, "oi_deduct_amt", "0.00");
                    put(&mut item, "oi_deduct_vat", "0.00");
                    deducted = (deducted + deduction) % 100_000_000;
                }
            }
            change(&mut item, "oi_paid", paid);
            change(&mut item, "oi_p_c", paid);
            put(&mut item, "oi_cr", paid);
            if cents(&item, "oi_paid") == total(&item) {
                put(&mut item, "oi_status", 1);
                put(&mut item, "oi_date_cleared", day);
            }
            inherited_clear = number(&item, "oi_date_cleared");
            store::insert(connection, "openitm3", &item)?;
        }
        if appropriated >= value {
            break;
        }
    }
    let mut item = invoices::blank(connection, "openitm3")?;
    for field in [
        "oi_p_c",
        "oi_net",
        "oi_extra",
        "oi_carriage",
        "oi_vat",
        "oi_discount",
        "oi_e_vat",
        "oi_c_vat",
        "oi_paid",
        "oi_deduct_amt",
        "oi_deduct_vat",
    ] {
        put(&mut item, field, "0.00");
    }
    put(&mut item, "oi_nos", code.get(..6).unwrap_or(""));
    put(
        &mut item,
        "oi_check",
        code.chars()
            .last()
            .and_then(|ch| ch.to_digit(10))
            .unwrap_or(0),
    );
    put(&mut item, "oi_invoice", batch_no * 1000 + 1);
    put(&mut item, "oi_date", day);
    put(&mut item, "oi_date_cleared", inherited_clear);
    put(&mut item, "oi_b_nos", batch_no);
    put(&mut item, "oi_b_item", 1);
    put(&mut item, "oi_type", if journal { 6 } else { 5 });
    put(&mut item, "oi_paid", money(value));
    put(&mut item, "oi_net", money(appropriated));
    put(&mut item, "oi_deduct_amt", money(deducted));
    store::insert(connection, "openitm3", &item)?;
    put(&mut sys, "first_sl_batch", batch_no + 1);
    put(&mut sys, "oi_3_flag", "Y");
    if !journal {
        put(&mut sys, "s_flag_p", 1);
    }
    store::insert(connection, "system", &sys)?;
    stores.finish()?;
    Ok(
        json!({"batch":format!("{batch_no}/001"),"customer":typed,"balanceBefore":money(before),"batchTotal":if journal {Value::Null}else{json!(money(value))},"appropriations":result}),
    )
}

fn refused_entry(stores: Stores, mut sys: Record, code: &str) -> Result<Value> {
    let next = number(&sys, "first_sl_batch") + 1;
    put(&mut sys, "first_sl_batch", next);
    put(&mut sys, "oi_3_flag", "Y");
    store::insert(&stores.connection, "system", &sys)?;
    stores.finish()?;
    Err(Error::refusal(code, ""))
}

fn row(cells: &[(usize, usize, String)]) -> String {
    let mut bytes = vec![b' '; 132];
    for (offset, width, value) in cells {
        for (index, ch) in value.bytes().take(*width).enumerate() {
            if offset + index < 132 {
                bytes[offset + index] = ch;
            }
        }
    }
    String::from_utf8(bytes).unwrap()
}
fn line(output: &mut String, value: &str, advance: usize) {
    output.push_str(&"\n".repeat(advance));
    output.push_str(&format!("{value:132}"));
}
fn edited(value: i64, width: usize, credit: bool, blank: bool, commas: bool) -> String {
    if blank && value == 0 {
        return " ".repeat(width);
    }
    let digits = width.saturating_sub(3 + usize::from(credit) * 2 + usize::from(commas));
    let value_abs = value.abs() % (10_i64.pow(digits as u32) * 100);
    let mut raw = money(value_abs);
    if commas {
        let point = raw.len() - 3;
        if point > 3 {
            raw.insert(point - 3, ',');
        }
    }
    if credit {
        raw.push_str(if value < 0 { "CR" } else { "  " });
    }
    format!("{raw:>width$}")
}
fn displayed_money(value: i64, width: usize) -> String {
    money(value % (10_i64.pow((width - 3) as u32) * 100))
}
fn screen_amount(raw: &str) -> Value {
    let raw = raw.trim().replace(',', "");
    if raw.is_empty() {
        return Value::Null;
    }
    let negative = raw.starts_with('-') || raw.ends_with('-');
    let digits = raw.trim_matches('-').trim_start_matches('0');
    let digits = if digits.is_empty() {
        "0".to_string()
    } else if digits.starts_with('.') {
        format!("0{digits}")
    } else {
        digits.to_string()
    };
    json!(format!(
        "{}{digits}",
        if negative && digits.chars().any(|ch| ch != '0' && ch != '.') {
            "-"
        } else {
            ""
        }
    ))
}
fn header(output: &mut String, sys: &Record, proof: bool) {
    line(
        output,
        &row(&[
            (
                0,
                48,
                if proof {
                    "SL095 (3.01.07)"
                } else {
                    "SL100 (3.01.12)"
                }
                .into(),
            ),
            (
                if proof { 48 } else { 56 },
                68,
                if proof {
                    "Payment And Journal Proof Report"
                } else {
                    "Cash Posting Report"
                }
                .into(),
            ),
            (124, 8, "Page   1".into()),
        ]),
        0,
    );
    line(
        output,
        &row(&[
            (0, 48, text(sys, "usera").into()),
            (122, 10, uk(number(sys, "run_date"))),
        ]),
        1,
    );
    line(
        output,
        if proof {
            "  Batch  Tp  Pay Date  <-------------Customer------------->    Value    Approp.    Ded'n    <--------Payment Appropriation--------->"
        } else {
            " Number   ---Date--  <------------Customer------------>  --Type--   Old Balance    New Balance    Payment   Deduction   Apportioned"
        },
        if proof { 3 } else { 2 },
    );
    line(
        output,
        if proof {
            "                       A/C               Name                                               Invoice   Date      Approp.     Balance "
        } else {
            ""
        },
        1,
    );
}

/// Proof the current payment batches, retaining allocations for the posting run.
pub fn proof(data: &Path, body: &Value) -> Result<Value> {
    fields(body, &[])?;
    check_start(data, "proof")?;
    let stores = Stores::open(
        data,
        &[("system", true), ("salesled", false), ("openitm3", false)],
    )?;
    let connection = &stores.connection;
    let mut sys = system(connection)?;
    let items = store::rows(
        connection,
        "SELECT * FROM openitm3 WHERE oi_type NOT IN (1,3) AND (oi_b_nos!=0 OR oi_b_item!=0) ORDER BY oi_b_nos,oi_b_item,oi_type DESC,oi_date,oi_invoice,oi_nos,oi_check",
        &[],
    )?;
    let mut output = String::new();
    header(&mut output, &sys, true);
    let mut payments = Vec::new();
    let mut sums = [[0_i64; 3]; 2];
    let mut save_customer = String::new();
    let mut saved_appropriation = 0;
    for item in &items {
        let typ = number(item, "oi_type");
        let code = customer(item);
        if (typ == 5 || typ == 6) && number(item, "oi_status") == 0 {
            let account = one(
                connection,
                "SELECT * FROM salesled WHERE sales_key=?",
                &[&code],
            )?;
            let value = cents(item, "oi_paid");
            let approp = cents(item, "oi_net");
            let deduction = cents(item, "oi_deduct_amt");
            let index = usize::from(typ == 6);
            sums[index][0] += value;
            sums[index][1] += approp;
            sums[index][2] += deduction;
            line(
                &mut output,
                &row(&[
                    (0, 5, format!("{:>5}", number(item, "oi_b_nos"))),
                    (5, 1, "/".into()),
                    (6, 4, format!("{:03} ", number(item, "oi_b_item"))),
                    (10, 2, if typ == 6 { "J " } else { "P " }.into()),
                    (12, 11, uk(number(item, "oi_date"))),
                    (23, 8, code.clone()),
                    (31, 29, text(&account, "sales_name").into()),
                    (
                        60,
                        11,
                        format!("{}  ", edited(value, 9, false, true, false)),
                    ),
                    (
                        71,
                        11,
                        format!("{}  ", edited(approp, 9, false, true, false)),
                    ),
                    (
                        82,
                        9,
                        format!("{}  ", edited(deduction, 7, false, true, false)),
                    ),
                ]),
                2,
            );
            if value != 0 && approp != 0 {
                payments.push(json!({"batch":batch(item),"type":if typ==6 {"J"}else{"P"},"date":iso(number(item,"oi_date")),"customer":code,"name":text(&account,"sales_name").chars().take(29).collect::<String>().trim_end(),"value":displayed_money(value,9),"appropriated":displayed_money(approp,9),"deduction":if deduction==0 {Value::Null}else{json!(displayed_money(deduction,7))},"appropriations":[]}));
            }
            save_customer = customer(item);
            saved_appropriation = approp;
        } else if typ == 2 && cents(item, "oi_paid") != 0 && code == save_customer {
            let approp = cents(item, "oi_paid").min(saved_appropriation);
            let balance = (total(item) - cents(item, "oi_paid")) % 100_000_000;
            line(
                &mut output,
                &row(&[
                    (91, 9, format!("{:>8} ", number(item, "oi_invoice"))),
                    (100, 10, uk(number(item, "oi_date"))),
                    (110, 9, edited(approp, 9, false, true, false)),
                    (119, 13, edited(balance, 13, true, true, false)),
                ]),
                1,
            );
            if approp != 0
                && balance != 0
                && let Some(payment) = payments.last_mut()
            {
                payment["appropriations"].as_array_mut().unwrap().push(json!({"invoice":number(item,"oi_invoice"),"date":iso(number(item,"oi_date")),"appropriated":money(approp),"balance":money(balance)}));
            }
        }
    }
    let mut totals = json!({"payments":{},"journals":{}});
    for (index, section) in ["payments", "journals"].iter().enumerate() {
        line(
            &mut output,
            &row(&[(
                30,
                14,
                if index == 0 {
                    "Payment Totals"
                } else {
                    "Journal Totals"
                }
                .into(),
            )]),
            if index == 0 { 4 } else { 2 },
        );
        line(&mut output, &row(&[(30, 14, "**************".into())]), 1);
        for (position, (label, value)) in [
            ("Payments", sums[index][0]),
            ("Appropriations", sums[index][1]),
            ("Unapplied Cash", sums[index][0] - sums[index][1]),
            ("Deductions Taken", sums[index][2]),
        ]
        .iter()
        .enumerate()
        {
            totals[*section][*label] = json!(money(*value));
            line(
                &mut output,
                &row(&[
                    (23, 17, label.to_string()),
                    (40, 10, edited(*value, 10, false, false, false)),
                ]),
                if position == 0 {
                    3
                } else if position == 3 {
                    2
                } else {
                    1
                },
            );
        }
    }
    output.push('\n');
    put(&mut sys, "s_flag_p", 2);
    put(&mut sys, "oi_3_flag", "Y");
    store::insert(connection, "system", &sys)?;
    invoices::finish_with_print(stores, data, "prt-1", &output, &output)?;
    Ok(json!({"payments":payments,"totals":totals}))
}

/// Post proofed payments and all associated balances in one multi-store transaction.
pub fn post(data: &Path, body: &Value) -> Result<Value> {
    fields(body, &["confirm"])?;
    let confirm = input_text(body, "confirm", "YES", 3)?.to_ascii_uppercase();
    check_start(data, "post")?;
    if confirm != "YES" {
        return Err(Error::refusal("NOTHING_PRINTED", ""));
    }
    let stores = Stores::open(
        data,
        &[
            ("system", true),
            ("salesled", true),
            ("openitm3", true),
            ("analysis", true),
            ("value", true),
            ("batch", true),
            ("posting", true),
        ],
    )?;
    let connection = &stores.connection;
    let mut sys = system(connection)?;
    invoices::defaults(connection)?;
    let mut sys4 = one(connection, "SELECT * FROM system_4 WHERE slot=4", &[])?;
    let mut batch_no = number(&sys, "next_batch");
    let mut slot = number(&sys, "postings") + 1;
    let mut count = 0;
    let mut batch_total = 0;
    let mut batch_start = slot;
    let mut output = String::new();
    header(&mut output, &sys, false);
    let mut entries = Vec::new();
    let mut sums = [[0_i64; 3]; 2];
    let mut deduction_count = 0;
    let mut items = store::rows(connection, "SELECT * FROM openitm3", &[])?;
    // SL100 reads bytewise keys: a padded customer followed by a little-endian binary-long.
    items.sort_by_cached_key(|item| {
        (
            format!("{:<6}{}", text(item, "oi_nos"), number(item, "oi_check")),
            (number(item, "oi_invoice") as i32).to_le_bytes(),
        )
    });
    for mut item in items {
        let typ = number(&item, "oi_type");
        if typ == 2 && number(&item, "oi_b_nos") != 0 && number(&item, "oi_b_item") != 0 {
            put(&mut item, "oi_b_nos", 0);
            put(&mut item, "oi_b_item", 0);
            put(&mut item, "oi_cr", 0);
            store::insert(connection, "openitm3", &item)?;
            continue;
        }
        if !(typ == 5 || typ == 6)
            || number(&item, "oi_status") == 1
            || (number(&item, "oi_b_nos") == 0 && number(&item, "oi_b_item") == 0)
        {
            continue;
        }
        let code = customer(&item);
        let mut account = one(
            connection,
            "SELECT * FROM salesled WHERE sales_key=?",
            &[&code],
        )?;
        let old = cents(&account, "sales_current") - cents(&account, "sales_unapplied");
        let payment = cents(&item, "oi_paid");
        let approp = cents(&item, "oi_net");
        let deduction = cents(&item, "oi_deduct_amt");
        change(&mut account, "sales_current", -approp - deduction);
        change(&mut account, "sales_unapplied", payment - approp);
        if cents(&account, "sales_current") < 0 {
            let credit = -cents(&account, "sales_current");
            change(&mut account, "sales_unapplied", credit);
            put(&mut account, "sales_current", "0.00");
        }
        let new = cents(&account, "sales_current") - cents(&account, "sales_unapplied");
        put(&mut account, "sales_last_pay", number(&item, "oi_date"));
        store::insert(connection, "salesled", &account)?;
        let index = usize::from(typ == 6);
        sums[index][0] += payment;
        sums[index][1] += deduction;
        sums[index][2] += approp;
        if deduction != 0 {
            deduction_count += 1;
        }
        if typ == 5 {
            change(&mut sys4, "sl_payments", payment);
        }
        line(
            &mut output,
            &row(&[
                (0, 5, format!("{:>5}", number(&item, "oi_b_nos"))),
                (5, 1, "/".into()),
                (6, 4, format!("{:03} ", number(&item, "oi_b_item"))),
                (10, 11, uk(number(&item, "oi_date"))),
                (21, 8, code.clone()),
                (29, 25, text(&account, "sales_name").into()),
                (
                    58,
                    11,
                    if typ == 6 { "Cr Journal" } else { "Payment" }.into(),
                ),
                (69, 11, edited(old, 11, true, false, false)),
                (83, 11, edited(new, 11, true, false, false)),
                (
                    96,
                    10,
                    format!("{} ", edited(payment, 9, false, false, false)),
                ),
                (
                    108,
                    10,
                    format!("{} ", edited(deduction, 9, false, false, false)),
                ),
                (
                    122,
                    11,
                    format!("{}  ", edited(approp, 9, false, false, false)),
                ),
            ]),
            1,
        );
        // Credit-marked and journal rows do not match the legacy report exporter's entry grammar.
        if old >= 0 && new >= 0 && typ == 5 {
            entries.push(json!({"batch":batch(&item),"date":iso(number(&item,"oi_date")),"customer":code,"name":text(&account,"sales_name").chars().take(25).collect::<String>().trim_end(),"type":"Payment","oldBalance":money(old),"newBalance":money(new),"payment":money(payment),"deduction":money(deduction),"apportioned":money(approp)}));
        }
        count += 1;
        batch_total += approp;
        let legend = format!(
            "{:05}/{:03}  :  {}",
            number(&item, "oi_b_nos"),
            number(&item, "oi_b_item"),
            text(&account, "sales_name")
        );
        let posting = json!({"slot":slot,"batch":batch_no,"post_number":count,"post_code":"SL","post_date":from_days(number(&item,"oi_date")).format("%d/%m/%y").to_string(),"post_dr":number(&sys,"sl_pay_ac"),"post_cr":number(&sys,"s_debtors"),"post_amount":money(approp),"post_legend":legend.chars().take(32).collect::<String>(),"dr_pc":0,"cr_pc":0,"vat_ac":0,"vat_pc":0,"post_vat_side":"CR","vat_amount":"0.00"});
        store::insert(connection, "posting", posting.as_object().unwrap())?;
        slot += 1;
        put(&mut item, "oi_paid", money(approp));
        put(&mut item, "oi_status", 1);
        store::insert(connection, "openitm3", &item)?;
        if count == 99 {
            write_batch(connection, &sys, batch_no, batch_start, count, batch_total)?;
            batch_no += 1;
            batch_start = slot;
            count = 0;
            batch_total = 0;
        }
    }
    write_batch(connection, &sys, batch_no, batch_start, count, batch_total)?;
    put(&mut sys, "next_batch", batch_no + 1);
    put(&mut sys, "postings", slot);
    put(&mut sys, "s_flag_p", 0);
    put(&mut sys, "oi_3_flag", "Y");
    let deduction = sums[0][1] + sums[1][1];
    if deduction != 0 {
        for second in ["d", ""] {
            if let Some(mut value) = store::rows(
                connection,
                "SELECT * FROM value WHERE va_system='S' AND va_first='z' AND va_second=?",
                &[&second],
            )?
            .into_iter()
            .next()
            {
                for field in ["va_t_this", "va_t_year"] {
                    let count = number(&value, field) - deduction_count;
                    put(&mut value, field, count);
                }
                for field in ["va_v_this", "va_v_year"] {
                    change(&mut value, field, -deduction);
                }
                store::insert(connection, "value", &value)?;
            }
        }
    }
    store::insert(connection, "system", &sys)?;
    store::insert(connection, "system_4", &sys4)?;
    let crash_body = output.clone();
    let mut totals = json!({"payments":{},"journals":{}});
    for (index, section) in ["payments", "journals"].iter().enumerate() {
        totals[*section] = json!({"payment":displayed_money(sums[index][0],9),"deduction":displayed_money(sums[index][1],9),"apportioned":displayed_money(sums[index][2],9)});
        line(
            &mut output,
            &row(&[
                (
                    29,
                    25,
                    if index == 0 {
                        "Payment Totals"
                    } else {
                        "Journal Totals"
                    }
                    .into(),
                ),
                (
                    96,
                    10,
                    format!("{} ", edited(sums[index][0], 9, false, false, false)),
                ),
                (
                    108,
                    10,
                    format!("{} ", edited(sums[index][1], 9, false, false, false)),
                ),
                (
                    122,
                    11,
                    format!("{}  ", edited(sums[index][2], 9, false, false, false)),
                ),
            ]),
            if index == 0 { 3 } else { 2 },
        );
    }
    output.push('\n');
    invoices::finish_with_print(stores, data, "prt-1", &crash_body, &output)?;
    Ok(json!({"entries":entries,"totals":totals}))
}
fn write_batch(
    connection: &Connection,
    sys: &Record,
    batch_no: i64,
    start: i64,
    count: i64,
    total: i64,
) -> Result<()> {
    let mut record = invoices::blank(connection, "batch")?;
    for field in ["input_gross", "actual_gross", "input_vat", "actual_vat"] {
        put(&mut record, field, "0.00");
    }
    for (field, value) in [
        ("ledger", 3),
        ("batch_nos", batch_no),
        ("batch_start", start),
        ("items", count),
        ("bcycle", number(sys, "cyclea")),
        ("entered", number(sys, "run_date")),
    ] {
        put(&mut record, field, value);
    }
    for (field, value) in [
        ("description", "Sales-Ledger Payments"),
        ("convention", "CR"),
        ("batch_def_code", "SL"),
        ("batch_def_vat", "O"),
    ] {
        put(&mut record, field, value);
    }
    put(&mut record, "input_gross", money(total));
    put(&mut record, "actual_gross", money(total));
    store::insert(connection, "batch", &record)
}

fn sorted_items(connection: &Connection) -> Result<Vec<Record>> {
    store::rows(
        connection,
        "SELECT * FROM openitm3 ORDER BY oi_nos,oi_check,oi_date,oi_invoice,oi_type",
        &[],
    )
}
fn age(day: i64, item: &Record) -> usize {
    let days = day - number(item, "oi_date");
    if days < 30 {
        0
    } else if days < 60 {
        1
    } else if days < 90 {
        2
    } else {
        3
    }
}
fn statement_item(
    output: &mut String,
    invoice: i64,
    day: i64,
    description: &str,
    amount: i64,
    remittance: i64,
) {
    line(
        output,
        &row(&[
            (
                2,
                8,
                if invoice == 0 {
                    String::new()
                } else {
                    format!("{invoice:>8}")
                },
            ),
            (13, 11, uk(day)),
            (24, 31, description.into()),
            (55, 12, edited(amount, 12, true, false, false)),
            (
                70,
                8,
                if invoice == 0 {
                    String::new()
                } else {
                    format!("{invoice:>8}")
                },
            ),
            (78, 13, edited(remittance, 13, true, false, false)),
        ]),
        1,
    );
}
/// Print statements for the selected account prefix, using the current open items.
pub fn statement(data: &Path, body: &Value) -> Result<Value> {
    fields(body, &["account", "message1", "message2"])?;
    let selection = input_text(body, "account", "", 7)?.to_ascii_uppercase();
    let lower = format!("{selection:7}");
    let upper = lower.replace(' ', "Z");
    let message1 = input_text(body, "message1", "", 64)?;
    let message2 = input_text(body, "message2", "", 64)?;
    check_start(data, "statement")?;
    let stores = Stores::open(
        data,
        &[("system", true), ("salesled", false), ("openitm3", false)],
    )?;
    let connection = &stores.connection;
    let mut sys = system(connection)?;
    // SL110 empties the sort file but leaves its reusable-sort flag set.
    let items = if text(&sys, "oi_3_flag") == "N" {
        Vec::new()
    } else {
        sorted_items(connection)?
    };
    let mut output = String::new();
    let mut statements = Vec::new();
    let day = number(&sys, "run_date");
    for account in store::rows(connection, "SELECT * FROM salesled ORDER BY sales_key", &[])? {
        let code = text(&account, "sales_key");
        if (!selection.is_empty() && (code < lower.as_str() || code > upper.as_str()))
            || cents(&account, "sales_current") == cents(&account, "sales_unapplied")
        {
            continue;
        }
        // Keep the PIC X(48) padding before splitting the combined address group.
        let addresses = format!(
            "{:48}{:48}",
            text(&account, "sales_addr1"),
            text(&account, "sales_addr2")
        );
        let delimiter = text(&sys, "sl_delim");
        let addresses = addresses
            .split(if delimiter.is_empty() {
                "\\"
            } else {
                delimiter
            })
            .collect::<Vec<_>>();
        line(
            &mut output,
            &row(&[(24, 32, text(&sys, "usera").into())]),
            1,
        );
        for index in 0..4 {
            let mut cells = vec![(
                24,
                24,
                text(&sys, &format!("address_{}", index + 1)).to_string(),
            )];
            if index == 0 {
                cells.push((69, 23, text(&sys, "usera").into()));
            } else {
                cells.push((69, 23, text(&sys, &format!("address_{index}")).to_string()));
            }
            line(&mut output, &row(&cells), 1);
        }
        line(
            &mut output,
            &row(&[(9, 32, text(&account, "sales_name").into())]),
            2,
        );
        for index in 0..4 {
            let mut cells = vec![(9, 32, addresses.get(index).unwrap_or(&"").to_string())];
            if index == 0 {
                cells.extend([(56, 10, uk(day)), (69, 10, uk(day)), (84, 7, code.into())]);
            }
            line(&mut output, &row(&cells), 1);
        }
        line(
            &mut output,
            &row(&[
                (9, 32, addresses.get(4).unwrap_or(&"").to_string()),
                (59, 7, code.into()),
            ]),
            1,
        );
        line(&mut output, "", 3);
        let mut ages = [0_i64; 4];
        let mut item_count = 0;
        let mut entries = Vec::new();
        if cents(&account, "sales_unapplied") != 0 {
            let value = -cents(&account, "sales_unapplied");
            statement_item(
                &mut output,
                0,
                day,
                "Unapplied Credit Balance",
                value,
                value,
            );
            ages[0] += value;
            item_count += 1;
        }
        for item in items
            .iter()
            .filter(|item| customer(item) == code && ![1, 4].contains(&number(item, "oi_type")))
        {
            let typ = number(item, "oi_type");
            let invoice = if typ == 5 || typ == 6 {
                0
            } else {
                number(item, "oi_invoice")
            };
            let description = match typ {
                2 => {
                    if text(item, "oi_description").is_empty() {
                        "Goods".into()
                    } else {
                        format!("Goods As Per - {}", text(item, "oi_description"))
                    }
                }
                3 => format!("Credit Note Re. Inv - {:>8}", number(item, "oi_cr")),
                6 => "Unapplied Credit Allocated".into(),
                _ => "Payment. Received With Thanks".into(),
            };
            let (value, out) = if typ == 2 {
                let out = total(item) - cents(item, "oi_paid");
                (
                    if out == 0 && cents(item, "oi_p_c") == 0 {
                        total(item)
                    } else {
                        out + cents(item, "oi_p_c")
                    },
                    out,
                )
            } else if typ == 3 {
                (total(item), total(item) + cents(item, "oi_paid"))
            } else {
                (
                    -cents(item, "oi_paid").abs(),
                    cents(item, "oi_net").abs() - cents(item, "oi_paid").abs(),
                )
            };
            statement_item(
                &mut output,
                invoice,
                number(item, "oi_date"),
                &description,
                value,
                out,
            );
            ages[age(day, item)] += out;
            item_count += 1;
            if invoice != 0 && value >= 0 && out >= 0 {
                entries.push(json!({"number":invoice,"date":iso(number(item,"oi_date")),"description":description.chars().take(31).collect::<String>(),"amount":money(value),"remittance":money(out)}));
            }
        }
        let skip = 32 - item_count;
        let advance = if skip >= 6 {
            line(
                &mut output,
                &row(&[(1, 64, message1.clone())]),
                (skip - 4) as usize,
            );
            line(&mut output, &row(&[(1, 64, message2.clone())]), 1);
            3
        } else {
            skip.max(0) as usize
        };
        let balance = ages.iter().sum::<i64>();
        line(
            &mut output,
            &row(&[
                (0, 12, edited(ages[0], 12, true, false, false)),
                (14, 12, edited(ages[1], 12, true, false, false)),
                (27, 12, edited(ages[2], 12, true, false, false)),
                (40, 12, edited(ages[3], 12, true, false, false)),
                (53, 12, edited(balance, 12, true, false, false)),
                (77, 12, edited(balance, 12, true, false, false)),
            ]),
            advance,
        );
        line(&mut output, "", 4);
        let mut result = json!({"account":code,"date":iso(day),"items":entries});
        if ages.iter().all(|value| *value >= 0) {
            for (field, value) in [
                ("current", ages[0]),
                ("days30", ages[1]),
                ("days60", ages[2]),
                ("days90", ages[3]),
                ("balance", balance),
                ("remittance", balance),
            ] {
                result[field] = json!(money(value));
            }
        }
        statements.push(result);
    }
    if !output.is_empty() {
        output.push('\n');
    }
    put(&mut sys, "oi_3_flag", "N");
    store::insert(connection, "system", &sys)?;
    invoices::finish_with_print(stores, data, "prt-2", &output, &output)?;
    Ok(json!({"statements":statements}))
}

/// Recompute aged debtors from current open items independently of statement sorting.
pub fn aged(data: &Path, body: &Value) -> Result<Value> {
    fields(body, &[])?;
    check_start(data, "aged")?;
    let stores = Stores::open(
        data,
        &[("system", true), ("salesled", false), ("openitm3", false)],
    )?;
    let connection = &stores.connection;
    let mut sys = system(connection)?;
    let mut sys4 = one(connection, "SELECT * FROM system_4 WHERE slot=4", &[])?;
    let items = sorted_items(connection)?;
    let day = number(&sys, "run_date");
    let mut output = String::new();
    aged_header(&mut output, &sys, 1, false);
    let mut customers: Vec<Value> = Vec::new();
    let mut counts = [0_i64; 4];
    let mut amounts = [0_i64; 4];
    let mut live = 0;
    let mut active = 0;
    let mut unapplied_count = 0;
    let mut unapplied_amount = 0;
    let mut credit_count = 0;
    let mut credit_amount = 0;
    let mut payment_count = 0;
    let mut late_count = 0;
    let mut late_amount = 0;
    let mut sales_balance = 0;
    // The sorted file retains the next customer's first item between accounts.
    let mut last_read: Option<&Record> = None;
    for account in store::rows(connection, "SELECT * FROM salesled ORDER BY sales_key", &[])? {
        live += 1;
        let balance = cents(&account, "sales_current") - cents(&account, "sales_unapplied");
        sales_balance += balance;
        if cents(&account, "sales_unapplied") != 0 && cents(&account, "sales_current") != 0 {
            unapplied_count += 1;
            unapplied_amount += cents(&account, "sales_unapplied");
        }
        if balance < 0 {
            credit_count += 1;
            credit_amount += balance;
        }
        let code = text(&account, "sales_key");
        let held_item = last_read.is_some_and(|item| customer(item) == code);
        let held_invoice = held_item && last_read.is_some_and(|item| number(item, "oi_type") != 1);
        let last = number(&account, "sales_last_inv").max(number(&account, "sales_last_pay"));
        if balance == 0
            && (last <= number(&sys, "s_end_cycle_date")
                || (number(&account, "sales_last_pay") != 0
                    && number(&account, "sales_last_pay") == number(&account, "sales_last_inv")
                    && !held_invoice))
        {
            continue;
        }
        active += 1;
        let mut ages = [0_i64; 4];
        let mut payments = 0;
        let mut first = true;
        let early_summary = cents(&account, "sales_unapplied") != 0 && !held_item;
        if cents(&account, "sales_unapplied") != 0 {
            line(
                &mut output,
                &row(&[
                    (0, 9, code.into()),
                    (9, 32, text(&account, "sales_name").into()),
                    (41, 13, text(&account, "sales_phone").into()),
                    (54, 20, "Unapplied Cash".into()),
                    (
                        121,
                        10,
                        edited(cents(&account, "sales_unapplied"), 10, false, false, false),
                    ),
                ]),
                2,
            );
            payments += cents(&account, "sales_unapplied");
            if early_summary {
                aged_summary(&mut output, &mut customers, &account, balance, &[0; 4], payments);
                payments = 0;
            }
            first = false;
        }
        for item in items
            .iter()
            .filter(|item| customer(item) == code && ![1, 4].contains(&number(item, "oi_type")))
        {
            let typ = number(item, "oi_type");
            let mut cells = Vec::new();
            if first {
                line(&mut output, "", 1);
                cells.extend([
                    (0, 9, code.into()),
                    (9, 32, text(&account, "sales_name").into()),
                    (41, 13, text(&account, "sales_phone").into()),
                ]);
            }
            let invoice = if typ == 5 || typ == 6 {
                0
            } else {
                number(item, "oi_invoice")
            };
            cells.extend([
                (
                    54,
                    8,
                    if invoice == 0 {
                        String::new()
                    } else {
                        format!("{invoice:>8}")
                    },
                ),
                (62, 1, text(item, "oi_hold_flag").into()),
                (64, 10, uk(number(item, "oi_date"))),
            ]);
            if typ == 5 || typ == 6 {
                payment_count += 1;
                payments += cents(item, "oi_paid");
                if typ == 5 || cents(item, "oi_deduct_amt") != 0 {
                    late_count += 1;
                    late_amount += cents(item, "oi_deduct_amt");
                }
                let value = if cents(item, "oi_paid") == cents(item, "oi_net") {
                    cells.push((120, 1, "<".into()));
                    cells.push((131, 1, ">".into()));
                    cents(item, "oi_paid")
                } else {
                    cents(item, "oi_paid") - cents(item, "oi_net")
                };
                cells.push((121, 10, edited(value, 10, false, false, false)));
            } else {
                let outstanding = if typ == 3 {
                    total(item) + cents(item, "oi_paid")
                } else {
                    total(item) - cents(item, "oi_paid")
                };
                let index = if outstanding < 0 { 0 } else { age(day, item) };
                ages[index] += outstanding;
                if typ == 2 {
                    amounts[index] += outstanding;
                    if outstanding != 0 {
                        counts[index] += 1;
                    }
                }
                let shown = if outstanding == 0 && index == 0 {
                    cells.push((74, 1, "<".into()));
                    cells.push((87, 1, ">".into()));
                    cents(item, "oi_paid")
                } else {
                    outstanding
                };
                let (offset, width) = [(75, 12), (88, 11), (99, 11), (110, 10)][index];
                cells.push((
                    offset,
                    width,
                    edited(shown, width, index == 0, false, false),
                ));
                if outstanding == cents(item, "oi_deduct_amt") && outstanding != 0 {
                    cells.push((63, 1, "L".into()));
                }
            }
            let rendered = row(&cells);
            line(&mut output, &rendered, 1);
            if first && invoice != 0 {
                customers.push(json!({"customer":code,"name":text(&account,"sales_name"),"telephone":if text(&account,"sales_phone").is_empty(){Value::Null}else{json!(text(&account,"sales_phone"))},"items":[]}));
            }
            // Unnamed dated lines belong to the last printed customer block.
            if let Some(exported) = customers.last_mut() {
                let mut result = json!({"invoice":if invoice==0 {Value::Null}else{json!(invoice)},"date":iso(number(item,"oi_date"))});
                for (index, field) in ["current", "days30", "days60", "days90", "payments"]
                    .iter()
                    .enumerate()
                {
                    let (start, end) =
                        [(75, 86), (86, 97), (97, 108), (108, 119), (119, 132)][index];
                    result[*field] = screen_amount(if index == 4 {
                        rendered[start..end].trim_matches([' ', '<', '>'])
                    } else {
                        &rendered[start..end]
                    });
                }
                exported["items"].as_array_mut().unwrap().push(result);
            }
            first = false;
        }
        if !early_summary {
            aged_summary(&mut output, &mut customers, &account, balance, &ages, payments);
        }
        last_read = items.iter().find(|item| customer(item).as_str() > code).or_else(|| items.last());
    }
    aged_header(&mut output, &sys, 2, true);
    line(
        &mut output,
        "                             Total       Current         30           60       90 & Over",
        1,
    );
    line(&mut output, "", 1);
    let mut statistics = serde_json::Map::new();
    let count = counts.iter().sum::<i64>();
    let amount = amounts.iter().sum::<i64>();
    let count_values = [count, counts[0], counts[1], counts[2], counts[3]];
    let amount_values = [amount, amounts[0], amounts[1], amounts[2], amounts[3]];
    for (label, values, integer) in [
        ("Number Of Invoices", count_values, true),
        ("Amount", amount_values, false),
    ] {
        let mut cells = vec![(0, 25, label.into())];
        for (index, value) in values.iter().enumerate() {
            cells.push((
                25 + index * 13,
                13,
                if integer {
                    format!("{}     ", group_integer(*value, 8))
                } else {
                    edited(*value, 13, true, false, true)
                },
            ));
        }
        line(&mut output, &row(&cells), 1);
        statistics.insert(
            label.into(),
            json!(
                values
                    .iter()
                    .map(|value| if integer {
                        value.to_string()
                    } else {
                        money(*value)
                    })
                    .collect::<Vec<_>>()
            ),
        );
    }
    let percent = amount_values.map(|value| {
        if amount != 0 {
            (value * 10000 + amount / 2) / amount
        } else {
            0
        }
    });
    let average = std::array::from_fn::<_, 5, _>(|index| {
        if count_values[index] != 0 {
            amount_values[index] / count_values[index]
        } else {
            0
        }
    });
    for (label, values) in [
        ("% of O/S Invoices", percent),
        ("Average O/S Amount", average),
    ] {
        let mut cells = vec![(0, 25, label.into())];
        for (index, value) in values.iter().enumerate() {
            cells.push((
                25 + index * 13,
                13,
                edited(
                    if index == 0 && (label.starts_with('%') || count == 0) {
                        10000
                    } else {
                        *value
                    },
                    13,
                    true,
                    false,
                    true,
                ),
            ));
        }
        line(&mut output, &row(&cells), 1);
    }
    line(
        &mut output,
        "                             Number       Amount",
        3,
    );
    for (index, (label, count, value)) in [
        ("Unapplied Cash", unapplied_count, unapplied_amount),
        ("Payments", payment_count, cents(&sys4, "sl_payments")),
        ("Credit Balances", credit_count, credit_amount),
        ("Late Charges", late_count, late_amount),
    ]
    .iter()
    .enumerate()
    {
        line(
            &mut output,
            &row(&[
                (0, 25, label.to_string()),
                (25, 13, format!("{}     ", group_integer(*count, 8))),
                (38, 13, edited(*value, 13, true, false, true)),
            ]),
            if index == 0 { 2 } else { 1 },
        );
        statistics.insert(
            label.to_string(),
            json!([
                count.to_string(),
                money(value.abs()) + if *value < 0 { "CR" } else { "" }
            ]),
        );
    }
    for (label, value) in [
        ("Number of Live Accounts", live),
        ("Number of Active Accounts", active),
    ] {
        line(
            &mut output,
            &row(&[
                (0, 25, label.into()),
                (25, 13, format!("{}     ", group_integer(value, 8))),
            ]),
            1,
        );
        statistics.insert(label.into(), json!([value.to_string()]));
    }
    let percent = if live != 0 { active * 10000 / live } else { 0 };
    line(
        &mut output,
        &row(&[
            (0, 25, "% Active".into()),
            (25, 13, edited(percent, 13, true, false, true)),
        ]),
        1,
    );
    statistics.insert("% Active".into(), json!([money(percent)]));
    line(&mut output, "  Reconciliation Data", 3);
    line(&mut output, "", 1);
    let brought = cents(&sys4, "sl_os_bal_last_month");
    let invoices = cents(&sys4, "sl_invoices_this_month");
    let credits = cents(&sys4, "sl_credit_notes_this_month");
    let payments = cents(&sys4, "sl_payments");
    let credit_deductions = cents(&sys4, "sl_credit_deductions");
    let carry = brought + invoices - credits - payments - late_amount - credit_deductions;
    for (label, value) in [
        ("Balance Brought Forward", brought),
        ("Plus: Invoices Posted", invoices),
    ] {
        stat_line(&mut output, label, value, 25, 1);
        statistics.insert(label.into(), json!([money(value)]));
    }
    line(
        &mut output,
        &row(&[(25, 26, "--------------------------".into())]),
        1,
    );
    stat_line(&mut output, "", brought + invoices, 38, 1);
    for (index, (label, value)) in [
        ("Less: Credit Notes Posted", credits),
        ("      Payments Posted", payments),
        ("      Pay Late Chgs Taken", late_amount),
        ("      CN Late Chgs Taken", credit_deductions),
    ]
    .iter()
    .enumerate()
    {
        stat_line(
            &mut output,
            label,
            *value,
            25,
            if index == 0 { 2 } else { 1 },
        );
        statistics.insert(label.trim().into(), json!([money(*value)]));
    }
    line(
        &mut output,
        &row(&[(25, 26, "--------------------------".into())]),
        1,
    );
    stat_line(
        &mut output,
        "",
        credits + payments + late_amount + credit_deductions,
        38,
        1,
    );
    line(&mut output, &row(&[(38, 13, "-------------".into())]), 2);
    stat_line(&mut output, "Balance Carried Forward", carry, 38, 1);
    line(&mut output, &row(&[(38, 13, "=============".into())]), 1);
    if carry >= 0 {
        statistics.insert("Balance Carried Forward".into(), json!([money(carry)]));
    }
    let variance = sales_balance - carry;
    put(&mut sys4, "sl_os_bal_this_month", money(sales_balance));
    put(&mut sys4, "sl_variance", money(variance));
    if variance != 0 {
        stat_line(&mut output, " Out Of Balance", variance, 25, 2);
        if variance > 0 {
            statistics.insert("Out Of Balance".into(), json!([money(variance)]));
        }
    }
    output.push('\n');
    // Ageing always reads current items here; the next statement may sort them.
    put(&mut sys, "oi_3_flag", "Y");
    store::insert(connection, "system", &sys)?;
    store::insert(connection, "system_4", &sys4)?;
    invoices::finish_with_print(stores, data, "prt-1", &output, &output)?;
    Ok(json!({"customers":customers,"statistics":statistics}))
}
fn aged_summary(
    output: &mut String,
    customers: &mut [Value],
    account: &Record,
    balance: i64,
    ages: &[i64; 4],
    payments: i64,
) {
    let mut cells = vec![
        (17, 7, "Terms:".into()),
        (24, 4, format!("{:>2}  ", number(account, "sales_credit"))),
        (28, 13, "Credit Limit:".into()),
        (41, 8, group_integer(number(account, "sales_limit"), 8)),
        (
            55,
            8,
            if balance < 0 { "Cr Bal:" } else { "Balance:" }.into(),
        ),
        (63, 11, edited(balance, 11, false, false, true)),
        (74, 13, edited(ages[0], 13, true, false, true)),
        (87, 11, edited(ages[1], 11, false, false, true)),
        (98, 11, edited(ages[2], 11, false, false, true)),
        (109, 11, edited(ages[3], 11, false, false, true)),
        (120, 11, edited(payments, 11, false, false, true)),
    ];
    let over = balance - number(account, "sales_limit") * 100;
    if over > 0 {
        cells.push((0, 5, "Over:".into()));
        cells.push((5, 12, format!("{}  ", edited(over, 10, false, false, true))));
    }
    line(output, &row(&cells), 1);
    line(output, "", 1);
    // The operation answer recognizes Balance summaries, but not Cr Bal lines.
    if balance >= 0 {
        if let Some(exported) = customers.last_mut() {
            for (field, value) in [
                ("terms", json!(number(account, "sales_credit"))),
                ("creditLimit", json!(number(account, "sales_limit").to_string())),
                ("balance", json!(money(balance))),
                ("current", json!(money(ages[0]))),
                ("days30", json!(money(ages[1]))),
                ("days60", json!(money(ages[2]))),
                ("days90", json!(money(ages[3]))),
                ("payments", json!(money(payments))),
            ] {
                exported[field] = value;
            }
        }
    }
}
fn group_integer(value: i64, width: usize) -> String {
    let mut raw = value.abs().to_string();
    if raw.len() > 3 {
        raw.insert(raw.len() - 3, ',');
    }
    format!("{raw:>width$}")
}
fn stat_line(output: &mut String, label: &str, value: i64, offset: usize, advance: usize) {
    line(
        output,
        &row(&[
            (0, 25, label.into()),
            (offset, 13, edited(value, 13, true, false, true)),
        ]),
        advance,
    );
}
fn aged_header(output: &mut String, sys: &Record, page: i64, statistics: bool) {
    if page > 1 {
        output.push('\x0c');
    }
    line(
        output,
        &row(&[
            (0, 56, "SL120 (3.01.07)".into()),
            (56, 68, "Aged Debtors Report".into()),
            (124, 8, format!("Page {page:>3}")),
        ]),
        0,
    );
    if page > 1 {
        line(output, "", 1);
    }
    line(
        output,
        &row(&[
            (0, 56, text(sys, "usera").into()),
            (
                56,
                20,
                if statistics {
                    "Account Statistics".into()
                } else {
                    format!("Current Period is {:>2}", number(sys, "cyclea"))
                },
            ),
            (122, 10, uk(number(sys, "run_date"))),
        ]),
        if page == 1 { 2 } else { 1 },
    );
    line(
        output,
        if statistics {
            ""
        } else {
            "Customer  Name                           Telephone     Invoice     Date       Current         30         60    90 & Over   Payments "
        },
        2,
    );
}
