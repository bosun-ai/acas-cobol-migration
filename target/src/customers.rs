//! Customer form maintenance, ledger enquiry and shared business date support.
use crate::store::{self, Error, Record, Stores, number, text};
use chrono::{Duration, NaiveDate};
use rust_decimal::{Decimal, prelude::ToPrimitive};
use serde_json::{Value, json};
use std::path::Path;

/// JSON field names, backing columns and screen widths for the customer form.
pub const TEXT_FIELDS: &[(&str, &str, usize)] = &[
    ("name", "sales_name", 30),
    ("address1", "sales_addr1", 48),
    ("address2", "sales_addr2", 48),
    ("deliveryName", "", 30),
    ("deliveryAddress1", "", 48),
    ("deliveryAddress2", "", 48),
    ("notes1", "", 48),
    ("notes2", "", 48),
    ("phone", "sales_phone", 13),
    ("extension", "sales_ext", 4),
    ("fax", "sales_fax", 13),
    ("email", "sales_email", 30),
];
const NUMBERS: &[(&str, &str, usize)] = &[
    ("minimumBalance", "sales_late_min", 4),
    ("maximumLateCharge", "sales_late_max", 4),
    ("creditPeriod", "sales_credit", 2),
    ("creditLimit", "sales_limit", 7),
];
const FLAGS: &[(&str, &str)] = &[
    ("lateCharges", "sales_late"),
    ("lateLetters", "sales_dunning"),
    ("emailInvoices", "email_invoice"),
    ("emailStatements", "email_statement"),
    ("emailLetters", "email_letters"),
];

fn valid_text(value: &Value, width: usize) -> Result<String, Error> {
    if value.is_null() {
        return Ok(String::new());
    }
    let value = value.as_str().ok_or_else(Error::validation)?;
    if value.len() > width || !value.bytes().all(|byte| (32..=126).contains(&byte)) {
        return Err(Error::validation());
    }
    Ok(value.trim_end().into())
}
fn key(code: &str) -> Result<String, Error> {
    valid_text(&json!(code), 7).map(|code| code.to_ascii_uppercase())
}
fn missing() -> Error {
    Error::refusal("W-003", "W-003 !!Customer Record Not Found!!")
}
fn system(connection: &rusqlite::Connection) -> Result<Record, Error> {
    store::rows(connection, "SELECT * FROM system WHERE slot=1", &[])?
        .pop()
        .ok_or_else(|| Error::refusal("STORE_ERROR", "System record missing"))
}
fn touch(connection: &rusqlite::Connection) -> Result<(), Error> {
    connection.execute("UPDATE system SET run_date=run_date WHERE slot=1", [])?;
    Ok(())
}
fn find(connection: &rusqlite::Connection, code: &str) -> Result<Record, Error> {
    store::rows(
        connection,
        "SELECT * FROM salesled WHERE sales_key=?",
        &[&code],
    )?
    .pop()
    .ok_or_else(missing)
}
fn form(
    connection: &rusqlite::Connection,
    record: &Record,
    shown_code: &str,
) -> Result<Record, Error> {
    let mut result = Record::new();
    result.insert("code".into(), json!(shown_code));
    for (field, column, _) in TEXT_FIELDS {
        result.insert((*field).into(), json!(text(record, column)));
    }
    for (field, column, _) in NUMBERS {
        result.insert((*field).into(), json!(number(record, column)));
    }
    for (field, column) in FLAGS {
        result.insert(
            (*field).into(),
            json!(if number(record, column) == 1 {
                "Y"
            } else {
                "N"
            }),
        );
    }
    let discount = text(record, "sales_discount").parse::<f64>().unwrap_or(0.0);
    result.insert("discount".into(), json!(format!("{discount:05.2}")));
    for (tag, kind, fields) in [
        (
            "delivery_tag",
            "D",
            vec!["deliveryName", "deliveryAddress1", "deliveryAddress2"],
        ),
        ("notes_tag", "N", vec!["notes1", "notes2"]),
    ] {
        if number(record, tag) != 0 {
            let delivery = store::rows(
                connection,
                "SELECT * FROM delivery WHERE deliv_key_type=? AND deliv_purchase_key=?",
                &[&kind, &text(record, "sales_key")],
            )?
            .pop();
            if let Some(delivery) = delivery {
                let columns = if kind == "D" {
                    vec!["deliv_name", "deliv_addr1", "deliv_addr2"]
                } else {
                    vec!["deliv_addr1", "deliv_addr2"]
                };
                for (field, column) in fields.iter().zip(columns) {
                    result.insert((*field).into(), json!(text(&delivery, column)));
                }
            } else {
                result.insert(
                    fields[0].into(),
                    json!(if kind == "D" {
                        "record not found"
                    } else {
                        "Record Not Found"
                    }),
                );
            }
        }
    }
    result.insert(
        "unappliedBalance".into(),
        json!(text(record, "sales_unapplied")),
    );
    result.insert(
        "currentBalance".into(),
        json!(text(record, "sales_current")),
    );
    for (field, column) in [
        ("lastInvoice", "sales_last_inv"),
        ("lastPayment", "sales_last_pay"),
    ] {
        let days = number(record, column);
        result.insert(
            field.into(),
            if days == 0 {
                Value::Null
            } else {
                json!(from_days(days).format("%d/%m/%Y").to_string())
            },
        );
    }
    Ok(result)
}

/// Enquire on a customer, retaining the operator's typed case in the displayed code.
pub fn get(data: &Path, code: &str) -> Result<Value, Error> {
    let lookup = key(code)?;
    let stores = Stores::open(
        data,
        &[("system", true), ("salesled", false), ("delivery", false)],
    )?;
    touch(&stores.connection)?;
    let record = find(&stores.connection, &lookup)?;
    let result = form(&stores.connection, &record, code.trim_end())?;
    stores.finish()?;
    Ok(Value::Object(result))
}

fn checksum(code: &str) -> Result<char, Error> {
    let alphabet = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-";
    if code.len() != 6 {
        return Err(Error::refusal("CUSTOMER_NUMBER_REJECTED", ""));
    }
    let mut sum = 0;
    for (index, character) in code.chars().enumerate() {
        let position = alphabet
            .find(character)
            .ok_or_else(|| Error::refusal("CUSTOMER_NUMBER_REJECTED", ""))?;
        sum += (position + 1) * (7 - index);
    }
    Ok(char::from(b'0' + ((11 - sum % 11) % 10) as u8))
}
fn rate(value: &Value) -> Result<String, Error> {
    if value.is_null() {
        return Ok("0.00".into());
    }
    let string = value.as_str().ok_or_else(Error::validation)?;
    let parts = string.split('.').collect::<Vec<_>>();
    if parts.len() > 2
        || parts[0].is_empty()
        || parts[0].len() > 2
        || !parts[0].bytes().all(|byte| byte.is_ascii_digit())
        || (parts.len() == 2
            && (parts[1].is_empty()
                || parts[1].len() > 2
                || !parts[1].bytes().all(|byte| byte.is_ascii_digit())))
    {
        return Err(Error::validation());
    }
    Ok(format!(
        "{:.2}",
        string.parse::<f64>().map_err(|_| Error::validation())?
    ))
}
fn validate_body(body: &Value, creating: bool) -> Result<(), Error> {
    let object = body.as_object().ok_or_else(Error::validation)?;
    for (field, value) in object {
        if creating && field == "code" {
            valid_text(value, 7)?;
        } else if let Some((_, _, width)) = TEXT_FIELDS.iter().find(|(name, _, _)| name == field) {
            valid_text(value, *width)?;
        } else if let Some((_, _, width)) = NUMBERS.iter().find(|(name, _, _)| name == field) {
            if !value.is_null()
                && !value
                    .as_u64()
                    .is_some_and(|number| number < 10u64.pow(*width as u32))
            {
                return Err(Error::validation());
            }
        } else if FLAGS.iter().any(|(name, _)| name == field) {
            valid_text(value, 1)?;
        } else if field == "discount" {
            rate(value)?;
        } else {
            return Err(Error::validation());
        }
    }
    Ok(())
}
fn blank_record(connection: &rusqlite::Connection) -> Result<Record, Error> {
    let columns = store::rows(connection, "PRAGMA main.table_info(salesled)", &[])?;
    let mut record = Record::new();
    for column in columns {
        let name = text(&column, "name");
        let value = if text(&column, "type") == "INTEGER" {
            json!(0)
        } else if name == "sales_discount"
            || name == "sales_current"
            || name == "sales_last"
            || name == "sales_unapplied"
            || name.starts_with("turnover_")
        {
            json!("0.00")
        } else {
            json!("")
        };
        record.insert(name.into(), value);
    }
    Ok(record)
}
fn address_valid(first: &str, second: &str, delimiter: &str) -> bool {
    let combined = format!("{first:48}{second:48}");
    let count = combined.matches(delimiter).count();
    (1..=4).contains(&count) && combined.find(delimiter).is_some_and(|index| index <= 30)
}

/// Set up or amend the customer and its delivery/notes records atomically.
pub fn save(data: &Path, code: Option<&str>, body: &Value) -> Result<Value, Error> {
    validate_body(body, code.is_none())?;
    let entered = match code {
        Some(code) => valid_text(&json!(code), 7)?,
        None => valid_text(body.get("code").unwrap_or(&Value::Null), 7)?,
    };
    let lookup = if code.is_none() {
        let first = entered
            .chars()
            .take(6)
            .collect::<String>()
            .to_ascii_uppercase();
        format!("{first}{}", checksum(&first)?)
    } else {
        key(&entered)?
    };
    let stores = Stores::open(
        data,
        &[("salesled", true), ("delivery", true), ("system", true)],
    )?;
    let connection = &stores.connection;
    let sys = system(connection)?;
    touch(connection)?;
    let mut record = if code.is_some() {
        find(connection, &lookup)?
    } else {
        if find(connection, &lookup).is_ok() {
            return Err(Error::refusal(
                "W-005",
                "W-005 !!Customer Record Already Exists!!",
            ));
        }
        let mut record = blank_record(connection)?;
        record.insert("sales_key".into(), json!(lookup));
        record.insert("sales_status".into(), json!(1));
        record.insert("sales_create_date".into(), json!(number(&sys, "run_date")));
        for (column, default) in [
            ("sales_late", "sl_charges"),
            ("sales_dunning", "sl_dunning"),
            ("sales_credit", "sl_credit"),
            ("sales_discount", "sl_disc"),
            ("sales_late_min", "sl_min"),
            ("sales_late_max", "sl_max"),
            ("sales_limit", "sl_limit"),
        ] {
            record.insert(column.into(), sys.get(default).cloned().unwrap_or(json!(0)));
        }
        record
    };
    let mut values = form(connection, &record, &entered)?;
    for (field, value) in body.as_object().unwrap() {
        if field != "code" {
            values.insert(field.clone(), value.clone());
        }
    }
    for (field, column, _) in TEXT_FIELDS {
        let value = valid_text(&values[*field], 100)?;
        values.insert((*field).into(), json!(value));
        if !column.is_empty() {
            record.insert((*column).into(), json!(value));
        }
    }
    let address_error = !address_valid(
        text(&values, "address1"),
        text(&values, "address2"),
        text(&sys, "sl_delim"),
    );
    let has_delivery = ["deliveryName", "deliveryAddress1", "deliveryAddress2"]
        .iter()
        .any(|field| !text(&values, field).is_empty());
    let delivery_error = has_delivery
        && !address_valid(
            text(&values, "deliveryAddress1"),
            text(&values, "deliveryAddress2"),
            text(&sys, "sl_delim"),
        );
    let mut flag_error = false;
    for (field, column) in FLAGS {
        let value = valid_text(&values[*field], 1)?.to_ascii_uppercase();
        if value != "Y" && value != "N" {
            flag_error = true;
        }
        record.insert((*column).into(), json!(if value == "Y" { 1 } else { 0 }));
    }
    if address_error || delivery_error {
        return Err(Error::refusal(
            "SL101",
            if flag_error {
                "SL101 Addr Err / W-018 ** Response Must Be (Y or N) ** / S-015 Press Return To Continue"
            } else {
                "SL101 Addr Err"
            },
        ));
    }
    if flag_error {
        return Err(Error::refusal(
            "W-018",
            "W-018 ** Response Must Be (Y or N) ** / S-015 Press Return To Continue",
        ));
    }
    for (field, column, _) in NUMBERS {
        record.insert(
            (*column).into(),
            json!(values[*field].as_i64().unwrap_or(0)),
        );
    }
    record.insert("sales_discount".into(), json!(rate(&values["discount"])?));
    let has_notes = !text(&values, "notes1").is_empty() || !text(&values, "notes2").is_empty();
    record.insert(
        "delivery_tag".into(),
        json!(if has_delivery { 1 } else { 0 }),
    );
    record.insert("notes_tag".into(), json!(if has_notes { 1 } else { 0 }));
    // Keep all customer, delivery, notes and menu changes within this multi-file commit.
    store::insert(connection, "salesled", &record)?;
    for (kind, present, name, address1, address2) in [
        (
            "D",
            has_delivery,
            text(&values, "deliveryName"),
            text(&values, "deliveryAddress1"),
            text(&values, "deliveryAddress2"),
        ),
        (
            "N",
            has_notes,
            "",
            text(&values, "notes1"),
            text(&values, "notes2"),
        ),
    ] {
        connection.execute(
            "DELETE FROM delivery WHERE deliv_key_type=? AND deliv_purchase_key=?",
            [kind, &lookup],
        )?;
        if present {
            connection.execute(
                "INSERT INTO delivery VALUES (?,?,?,?,?)",
                [kind, &lookup, name, address1, address2],
            )?;
        }
    }
    stores.finish()?;
    Ok(
        json!({"code":if code.is_none() {format!("{}{}",entered.chars().take(6).collect::<String>(),lookup.chars().last().unwrap())} else {entered}}),
    )
}

/// Mark an inactive account dormant, or remove it together with delivery and notes.
pub fn delete(data: &Path, code: &str, dormant: bool) -> Result<Value, Error> {
    let lookup = key(code)?;
    let stores = Stores::open(
        data,
        &[("salesled", true), ("delivery", true), ("system", true)],
    )?;
    touch(&stores.connection)?;
    let record = find(&stores.connection, &lookup)?;
    if text(&record, "sales_current").parse::<f64>().unwrap_or(0.0) != 0.0
        || text(&record, "sales_unapplied")
            .parse::<f64>()
            .unwrap_or(0.0)
            != 0.0
    {
        return Err(Error::refusal(
            "SL109",
            "SL109 <<<Can not Delete currently active account>>>",
        ));
    }
    if dormant {
        stores.connection.execute(
            "UPDATE salesled SET sales_status=0 WHERE sales_key=?",
            [&lookup],
        )?;
    } else {
        stores
            .connection
            .execute("DELETE FROM salesled WHERE sales_key=?", [&lookup])?;
        stores
            .connection
            .execute("DELETE FROM delivery WHERE deliv_purchase_key=?", [&lookup])?;
    }
    stores.finish()?;
    Ok(json!({"code":code.trim_end(),"deleted":!dormant,"dormant":dormant}))
}

fn base_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(1600, 12, 31).unwrap()
}

fn cents(record: &Record, field: &str) -> i64 {
    (text(record, field).parse::<Decimal>().unwrap_or_default() * Decimal::from(100))
        .to_i64()
        .unwrap_or(0)
}

fn money(amount: i64) -> String {
    Decimal::new(amount, 2).to_string()
}

/// Convert a COBOL INTEGER-OF-DATE day number to its calendar date.
pub fn from_days(days: i64) -> NaiveDate {
    base_date()
        .checked_add_signed(Duration::days(days))
        .unwrap_or(base_date())
}
/// Read the business date, or validate and persist an explicitly supplied date.
pub fn business_date(data: &Path, body: Option<&Value>) -> Result<Value, Error> {
    let stores = Stores::open(
        data,
        if body.is_some() {
            &[("system", true), ("analysis", true), ("value", true)]
        } else {
            &[("system", false)]
        },
    )?;
    if body.is_some() {
        crate::invoices::defaults(&stores.connection)?;
    }
    let result = (|| {
        let mut days = number(&system(&stores.connection)?, "run_date");
        if let Some(body) = body {
            let object = body.as_object().ok_or_else(Error::validation)?;
            if object.keys().any(|field| field != "date") {
                return Err(Error::validation());
            }
            let value = body.get("date").unwrap_or(&Value::Null);
            if !value.is_null() && !value.is_string() {
                return Err(Error::validation());
            }
            let input = value.as_str().unwrap_or("");
            if !input.is_empty()
                && (input.len() != 10
                    || !input.bytes().enumerate().all(|(index, byte)| {
                        if index == 4 || index == 7 {
                            byte == b'-'
                        } else {
                            byte.is_ascii_digit()
                        }
                    }))
            {
                return Err(Error::validation());
            }
            let date = NaiveDate::parse_from_str(input, "%Y-%m-%d")
                .ok()
                .filter(|date| *date > base_date())
                .ok_or_else(|| Error::refusal("ST005", "ST005 Invalid Date"))?;
            days = date.signed_duration_since(base_date()).num_days();
            stores
                .connection
                .execute("UPDATE system SET run_date=? WHERE slot=1", [days])?;
        }
        let result = json!({"date":from_days(days).format("%Y-%m-%d").to_string()});
        Ok(result)
    })();
    if !result
        .as_ref()
        .is_err_and(|error: &Error| error.code == "STORE_ERROR")
    {
        stores.finish()?;
    }
    result
}

/// Show posted open items, unposted invoice amounts and day-based ageing buckets.
pub fn ledger(data: &Path, code: &str) -> Result<Value, Error> {
    let lookup = key(code)?;
    let stores = Stores::open(data, &[("system", true)])?;
    let sys = system(&stores.connection)?;
    if number(&sys, "file_status__19") != 1 {
        return Err(Error::refusal(
            "T-019",
            "T-019 **Sales Transactions Not Posted** / S-015 Press Return To Continue",
        ));
    }
    drop(stores);
    let mut needed = vec![("system", true), ("salesled", false), ("openitm3", false)];
    if number(&sys, "s_flag_i") == 1 {
        needed.push(("invoice", false));
    }
    let stores = Stores::open(data, &needed)?;
    touch(&stores.connection)?;
    let record = find(&stores.connection, &lookup).map_err(|error| {
        if error.code == "W-003" {
            Error::refusal("CUSTOMER_NOT_FOUND", "")
        } else {
            error
        }
    })?;
    let items = store::rows(
        &stores.connection,
        "SELECT * FROM openitm3 WHERE oi_nos=? AND oi_check=? ORDER BY oi_invoice",
        &[
            &&lookup[..lookup.len().min(6)],
            &lookup
                .chars()
                .last()
                .and_then(|digit| digit.to_digit(10))
                .unwrap_or(0),
        ],
    )?;
    let item_count = items.len();
    let mut open_items = Vec::new();
    let mut ages = [0_i64; 4];
    for item in items {
        let amount = [
            "oi_net",
            "oi_extra",
            "oi_carriage",
            "oi_vat",
            "oi_discount",
            "oi_e_vat",
            "oi_deduct_amt",
            "oi_deduct_vat",
            "oi_c_vat",
        ]
        .iter()
        .map(|field| cents(&item, field))
        .sum::<i64>();
        let kind = number(&item, "oi_type");
        let paid = cents(&item, "oi_paid") * if kind == 3 { -1 } else { 1 };
        let outstanding = if kind == 2 || kind == 3 {
            amount - paid
        } else {
            0
        };
        if kind == 2 || kind == 3 {
            let age = number(&sys, "run_date") - number(&item, "oi_date");
            ages[if age < 30 {
                0
            } else if age < 60 {
                1
            } else if age < 90 {
                2
            } else {
                3
            }] += outstanding;
        }
        let description = match kind {
            1 => "Receipt".into(),
            2 => format!("Goods - {}", text(&item, "oi_description")),
            3 => format!("CN.Re Inv -{}", number(&item, "oi_cr")),
            5 => "Payment".into(),
            6 => "Journal Payment".into(),
            _ => String::new(),
        };
        let description = description
            .chars()
            .take(19)
            .collect::<String>()
            .trim_end()
            .to_string();
        if kind != 5 && kind != 6 {
            open_items.push(json!({"number":number(&item,"oi_invoice"),"date":from_days(number(&item,"oi_date")).format("%Y-%m-%d").to_string(),"description":description,"invoiced":money(amount),"paid":money(if kind==1 {amount} else {paid}),"balance":money(outstanding)}));
        }
    }
    let year = ["turnover_q1", "turnover_q2", "turnover_q3", "turnover_q4"]
        .iter()
        .map(|field| cents(&record, field))
        .sum::<i64>();
    let mut unposted = 0_i64;
    if number(&sys, "s_flag_i") == 1 {
        for header in store::rows(
            &stores.connection,
            "SELECT * FROM invoice_header WHERE ih_nos=? AND ih_check=? AND ih_test=0 AND ih_status!='z' AND ih_type IN (2,3)",
            &[
                &&lookup[..lookup.len().min(6)],
                &lookup
                    .chars()
                    .last()
                    .and_then(|digit| digit.to_digit(10))
                    .unwrap_or(0),
            ],
        )? {
            let amount = [
                "ih_net",
                "ih_extra",
                "ih_carriage",
                "ih_discount",
                "ih_vat",
                "ih_c_vat",
                "ih_e_vat",
                "ih_deduct_amt",
                "ih_deduct_vat",
            ]
            .iter()
            .map(|field| cents(&header, field))
            .sum::<i64>();
            unposted += amount
                * if number(&header, "ih_type") == 3 {
                    -1
                } else {
                    1
                };
        }
    }
    let result = json!({"balance":text(&record,"sales_current"),"yearToDate":(year/100).to_string(),"unapplied":if cents(&record,"sales_unapplied")==0 {Value::Null} else {json!(text(&record,"sales_unapplied"))},"creditLimit":number(&record,"sales_limit").to_string(),"unposted":if unposted==0 {Value::Null} else {json!(money(unposted))},"openItems":open_items,"ageing":{"openItems":item_count,"outstanding":money(ages.iter().sum()),"current":money(ages[0]),"days30":money(ages[1]),"days60":money(ages[2]),"days90":money(ages[3])}});
    stores.finish()?;
    Ok(result)
}
