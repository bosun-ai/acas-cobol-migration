//! Customer maintenance and ledger enquiry, ported from sl010 and sl020.
use crate::{
    runtime::{self, AppState, Error, Record, Result, ascii, integer, text},
    web,
};
use axum::{
    Json,
    extract::{Path, Query, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use rusqlite::{Connection, types::Value as SqlValue};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};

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
pub const FLAGS: &[(&str, &str)] = &[
    ("lateCharges", "sales_late"),
    ("lateLetters", "sales_dunning"),
    ("emailInvoices", "email_invoice"),
    ("emailStatements", "email_statement"),
    ("emailLetters", "email_letters"),
];
pub const NUMBERS: &[(&str, &str, usize)] = &[
    ("minimumBalance", "sales_late_min", 4),
    ("maximumLateCharge", "sales_late_max", 4),
    ("creditPeriod", "sales_credit", 2),
    ("creditLimit", "sales_limit", 7),
];

fn validate(input: &mut Record, create: bool) -> Result<()> {
    for (name, value) in input.iter_mut() {
        if name == "code" && create {
            let code = value
                .as_str()
                .ok_or_else(|| Error::validation("code must be text"))?;
            runtime::validate_code(code, 6)?;
        } else if let Some((_, _, width)) = TEXT_FIELDS.iter().find(|(field, _, _)| field == name) {
            if !value.as_str().is_some_and(|text| ascii(text, *width)) {
                return Err(Error::validation(&format!("Invalid {name}")));
            }
        } else if FLAGS.iter().any(|(field, _)| field == name) {
            if !value.as_str().is_some_and(|text| ascii(text, 1)) {
                return Err(Error::validation(&format!("Invalid {name}")));
            }
        } else if let Some((_, _, width)) = NUMBERS.iter().find(|(field, _, _)| field == name) {
            let string = if let Some(string) = value.as_str() {
                string.to_string()
            } else {
                value.to_string()
            };
            if string.is_empty()
                || string.len() > *width
                || !string.bytes().all(|byte| byte.is_ascii_digit())
            {
                return Err(Error::validation(&format!("Invalid {name}")));
            }
            *value = json!(string.parse::<i64>().map_err(|_| Error::validation(name))?);
        } else if name == "discount" {
            let string = value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string());
            let parts: Vec<_> = string.split('.').collect();
            if parts.len() > 2
                || parts[0].is_empty()
                || parts[0].len() > 2
                || !parts[0].bytes().all(|byte| byte.is_ascii_digit())
                || (parts.len() == 2
                    && (parts[1].is_empty()
                        || parts[1].len() > 2
                        || !parts[1].bytes().all(|byte| byte.is_ascii_digit())))
            {
                return Err(Error::validation("Invalid discount"));
            }
            let number: Decimal = string
                .parse()
                .map_err(|_| Error::validation("Invalid discount"))?;
            *value = json!(format!("{number:.2}"));
        } else {
            return Err(Error::validation(&format!("Unknown field {name}")));
        }
    }
    if create && !input.contains_key("code") {
        return Err(Error::validation("code is required"));
    }
    Ok(())
}

/// maps09's one-based alphabet weighting and single-digit modulo-11 folding.
pub fn checked_code(code: &str) -> Option<String> {
    let code = code.to_ascii_uppercase();
    if code.len() != 6 {
        return None;
    }
    let alphabet = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-";
    let mut sum = 0;
    for (index, letter) in code.bytes().enumerate() {
        sum += (alphabet.iter().position(|item| *item == letter)? + 1) * (7 - index);
    }
    Some(format!("{code}{}", (11 - sum % 11) % 10))
}

fn find(connection: &Connection, code: &str, ledger: bool) -> Result<Record> {
    runtime::one(
        connection,
        "SELECT * FROM salesled.salesled WHERE sales_key=?",
        &[SqlValue::Text(code.to_ascii_uppercase())],
    )?
    .ok_or_else(|| {
        if ledger {
            Error::refusal("CUSTOMER_NOT_FOUND", "")
        } else {
            Error::refusal("W-003", "W-003 !!Customer Record Not Found!!")
        }
    })
}

fn ready(system: &Record) -> Result<()> {
    if text(system, "sales_ledger") != "Y" {
        return Err(Error::refusal(
            "SL103",
            "SL103 Sales Ledger files have not been set up yet / SL104 Do you wish to create them (Y/N) ? [ ]",
        ));
    }
    Ok(())
}

fn form(connection: &Connection, row: &Record) -> Result<Record> {
    let mut result = Record::new();
    result.insert("code".into(), row["sales_key"].clone());
    for (field, column, _) in TEXT_FIELDS {
        result.insert(
            (*field).into(),
            json!(if column.is_empty() {
                ""
            } else {
                text(row, column)
            }),
        );
    }
    for (field, column) in FLAGS {
        result.insert(
            (*field).into(),
            json!(if integer(row, column) == 1 { "Y" } else { "N" }),
        );
    }
    for (field, column, _) in NUMBERS {
        result.insert((*field).into(), json!(integer(row, column)));
    }
    let discount: Decimal = text(row, "sales_discount").parse().unwrap_or_default();
    result.insert("discount".into(), json!(format!("{discount:05.2}")));
    result.insert(
        "unappliedBalance".into(),
        json!(text(row, "sales_unapplied")),
    );
    result.insert("currentBalance".into(), json!(text(row, "sales_current")));
    result.insert(
        "lastInvoice".into(),
        runtime::day(integer(row, "sales_last_inv")),
    );
    result.insert(
        "lastPayment".into(),
        runtime::day(integer(row, "sales_last_pay")),
    );
    for (tag, kind, fields) in [
        (
            "delivery_tag",
            "D",
            ["deliveryName", "deliveryAddress1", "deliveryAddress2"],
        ),
        ("notes_tag", "N", ["", "notes1", "notes2"]),
    ] {
        if integer(row, tag) != 0 {
            if let Some(delivery) = runtime::one(
                connection,
                "SELECT * FROM delivery.delivery WHERE deliv_key_type=? AND deliv_purchase_key=?",
                &[
                    SqlValue::Text(kind.into()),
                    SqlValue::Text(text(row, "sales_key").into()),
                ],
            )? {
                for (field, column) in
                    fields
                        .iter()
                        .zip(["deliv_name", "deliv_addr1", "deliv_addr2"])
                {
                    if !field.is_empty() {
                        result.insert((*field).into(), delivery[column].clone());
                    }
                }
            } else if kind == "D" {
                result.insert("deliveryName".into(), json!("record not found"));
            } else {
                result.insert("notes1".into(), json!("Record Not Found"));
            }
        }
    }
    Ok(result)
}

pub async fn get(
    State(state): State<Arc<AppState>>,
    Path(code): Path<String>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response> {
    runtime::validate_code(&code, 7)?;
    if !query.is_empty() {
        return Err(Error::validation("Unknown query field"));
    }
    let answer = state.sales(&headers, |connection, system| {
        ready(system)?;
        runtime::attach(connection, &state.data, "salesled", true)?;
        runtime::attach(connection, &state.data, "delivery", false)?;
        form(connection, &find(connection, &code, false)?)
    });
    if web::wants_html(&headers) {
        Ok(web::customer(answer).into_response())
    } else {
        Ok(Json(answer?).into_response())
    }
}

fn initial(connection: &Connection, system: &Record, code: &str) -> Result<Record> {
    let columns = runtime::rows(connection, "PRAGMA salesled.table_info(salesled)", &[])?;
    let mut row = Record::new();
    for column in columns {
        let name = text(&column, "name");
        row.insert(
            name.into(),
            if text(&column, "type") == "INTEGER" {
                json!(0)
            } else if [
                "sales_discount",
                "sales_current",
                "sales_last",
                "sales_unapplied",
                "turnover_q1",
                "turnover_q2",
                "turnover_q3",
                "turnover_q4",
            ]
            .contains(&name)
            {
                json!("0.00")
            } else {
                json!("")
            },
        );
    }
    row.insert("sales_key".into(), json!(code));
    row.insert("sales_status".into(), json!(1));
    for (column, default) in [
        ("sales_late", "sl_charges"),
        ("sales_dunning", "sl_dunning"),
        ("sales_credit", "sl_credit"),
        ("sales_discount", "sl_disc"),
        ("sales_late_min", "sl_min"),
        ("sales_late_max", "sl_max"),
        ("sales_limit", "sl_limit"),
        ("sales_create_date", "run_date"),
    ] {
        row.insert(column.into(), system[default].clone());
    }
    Ok(row)
}

fn valid_address(first: &str, second: &str, delimiter: &str) -> bool {
    let address = format!("{first:48}{second:48}");
    let delimiter = if delimiter.is_empty() {
        "\\"
    } else {
        delimiter
    };
    (1..=4).contains(&address.matches(delimiter).count())
        && address
            .find(delimiter)
            .is_some_and(|position| position <= 30)
}
fn apply(row: &mut Record, form: &Record) {
    for (field, column, _) in TEXT_FIELDS {
        if !column.is_empty() {
            row.insert((*column).into(), json!(text(form, field).trim_end()));
        }
    }
    for (field, column, _) in NUMBERS {
        row.insert((*column).into(), form[*field].clone());
    }
    for (field, column) in FLAGS {
        row.insert(
            (*column).into(),
            json!(if text(form, field).eq_ignore_ascii_case("Y") {
                1
            } else {
                0
            }),
        );
    }
    let discount: Decimal = text(form, "discount").parse().unwrap_or_default();
    row.insert("sales_discount".into(), json!(format!("{discount:.2}")));
}
fn store_form(
    connection: &Connection,
    system: &Record,
    row: &mut Record,
    current: &mut Record,
    changes: &Record,
    create: bool,
) -> Result<()> {
    current.extend(changes.clone());
    if !valid_address(
        text(current, "address1"),
        text(current, "address2"),
        text(system, "sl_delim"),
    ) {
        return Err(Error::refusal("SL101", "SL101 Addr Err"));
    }
    let delivery = ["deliveryName", "deliveryAddress1", "deliveryAddress2"]
        .iter()
        .any(|field| !text(current, field).trim().is_empty());
    if delivery
        && !valid_address(
            text(current, "deliveryAddress1"),
            text(current, "deliveryAddress2"),
            text(system, "sl_delim"),
        )
    {
        return Err(Error::refusal("SL101", "SL101 Addr Err"));
    }
    if FLAGS.iter().any(|(field, _)| {
        !matches!(
            text(current, field).to_ascii_uppercase().as_str(),
            "Y" | "N"
        )
    }) {
        return Err(Error::refusal(
            "W-018",
            "W-018 ** Response Must Be (Y or N) ** / S-015 Press Return To Continue",
        ));
    }
    apply(row, current);
    row.insert("delivery_tag".into(), json!(i64::from(delivery)));
    let notes = ["notes1", "notes2"]
        .iter()
        .any(|field| !text(current, field).trim().is_empty());
    row.insert("notes_tag".into(), json!(i64::from(notes)));
    runtime::atomic(connection, || {
        runtime::save(connection, "salesled.salesled", row, create, "sales_key")?;
        for (kind, exists, name, address1, address2) in [
            (
                "D",
                delivery,
                text(current, "deliveryName"),
                text(current, "deliveryAddress1"),
                text(current, "deliveryAddress2"),
            ),
            (
                "N",
                notes,
                "",
                text(current, "notes1"),
                text(current, "notes2"),
            ),
        ] {
            if exists {
                connection.execute("INSERT INTO delivery.delivery (deliv_key_type,deliv_purchase_key,deliv_name,deliv_addr1,deliv_addr2) VALUES (?1,?2,?3,?4,?5) ON CONFLICT(deliv_key_type,deliv_purchase_key) DO UPDATE SET deliv_name=excluded.deliv_name,deliv_addr1=excluded.deliv_addr1,deliv_addr2=excluded.deliv_addr2",
                    [kind,text(row,"sales_key"),name.trim_end(),address1.trim_end(),address2.trim_end()])?;
            } else {
                connection.execute("DELETE FROM delivery.delivery WHERE deliv_key_type=?1 AND deliv_purchase_key=?2",[kind,text(row,"sales_key")])?;
            }
        }
        Ok(())
    })
}

pub async fn create(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Response> {
    let mut input = runtime::body(body)?;
    validate(&mut input, true)?;
    let answer = state.sales(&headers, |connection, system| {
        ready(system)?;
        runtime::attach(connection, &state.data, "salesled", true)?;
        runtime::attach(connection, &state.data, "delivery", true)?;
        let code = checked_code(text(&input, "code"))
            .ok_or_else(|| Error::refusal("CUSTOMER_NUMBER_REJECTED", ""))?;
        if runtime::one(
            connection,
            "SELECT * FROM salesled.salesled WHERE sales_key=?",
            &[SqlValue::Text(code.clone())],
        )?
        .is_some()
        {
            return Err(Error::refusal(
                "W-005",
                "W-005 !!Customer Record Already Exists!!",
            ));
        }
        let mut row = initial(connection, system, &code)?;
        let mut current = form(connection, &row)?;
        store_form(connection, system, &mut row, &mut current, &input, true)?;
        Ok(json!({"code":format!("{}{}",text(&input,"code"), &code[6..])}))
    })?;
    Ok((StatusCode::CREATED, Json(answer)).into_response())
}
pub async fn amend(
    State(state): State<Arc<AppState>>,
    Path(code): Path<String>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    runtime::validate_code(&code, 7)?;
    let mut input = runtime::body(body)?;
    validate(&mut input, false)?;
    state.sales(&headers, |connection, system| {
        ready(system)?;
        runtime::attach(connection, &state.data, "salesled", true)?;
        runtime::attach(connection, &state.data, "delivery", true)?;
        let mut row = find(connection, &code, false)?;
        let mut current = form(connection, &row)?;
        store_form(connection, system, &mut row, &mut current, &input, false)?;
        Ok(Json(json!({"code":code})))
    })
}
pub async fn delete(
    State(state): State<Arc<AppState>>,
    Path(code): Path<String>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>> {
    runtime::validate_code(&code, 7)?;
    if query.keys().any(|key| key != "dormant") {
        return Err(Error::validation("Unknown query field"));
    }
    let dormant = match query.get("dormant").map(String::as_str).unwrap_or("false") {
        "true" | "True" => true,
        "false" | "False" => false,
        _ => return Err(Error::validation("dormant must be true or false")),
    };
    state.sales(&headers, |connection,system| {
        ready(system)?;
        runtime::attach(connection,&state.data,"salesled",true)?;
        runtime::attach(connection,&state.data,"delivery",true)?;
        let row = find(connection,&code,false)?;
        if decimal(&row,"sales_current") != Decimal::ZERO || decimal(&row,"sales_unapplied") != Decimal::ZERO {
            return Err(Error::refusal("SL109","SL109 <<<Can not Delete currently active account>>>"));
        }
        runtime::atomic(connection,|| {
            if dormant { connection.execute("UPDATE salesled.salesled SET sales_status=0 WHERE sales_key=?",[text(&row,"sales_key")])?; }
            else {
                connection.execute("DELETE FROM delivery.delivery WHERE deliv_purchase_key=? AND deliv_key_type IN ('D','N')",[text(&row,"sales_key")])?;
                connection.execute("DELETE FROM salesled.salesled WHERE sales_key=?",[text(&row,"sales_key")])?;
            }
            Ok(())
        })?;
        Ok(Json(json!({"code":code,"deleted":!dormant,"dormant":dormant})))
    })
}
fn decimal(row: &Record, column: &str) -> Decimal {
    text(row, column).parse().unwrap_or_default()
}
fn money(value: Decimal) -> Value {
    json!(format!("{value:.2}"))
}

pub async fn ledger(
    State(state): State<Arc<AppState>>,
    Path(code): Path<String>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>> {
    runtime::validate_code(&code, 7)?;
    if !query.is_empty() {
        return Err(Error::validation("Unknown query field"));
    }
    state.sales(&headers,|connection,system| {
        if integer(system,"file_status__19") != 1 { return Err(Error::refusal("T-019","T-019 **Sales Transactions Not Posted** / S-015 Press Return To Continue")); }
        if integer(system,"s_flag_i") == 1 { runtime::attach(connection,&state.data,"invoice",false)?; }
        runtime::attach(connection,&state.data,"salesled",false)?;
        runtime::attach(connection,&state.data,"openitm3",false)?;
        let row = find(connection,&code,true)?;
        let key = text(&row,"sales_key");
        let items = runtime::rows(connection,"SELECT * FROM openitm3.openitm3 WHERE oi_nos=? AND oi_check=? ORDER BY oi_invoice",
            &[SqlValue::Text(key[..6].into()),SqlValue::Integer(key[6..].parse().unwrap_or(0))])?;
        let mut ageing = [Decimal::ZERO;4];
        let mut displayed = Vec::new();
        let item_count = items.len().min(100);
        for item in items {
            let kind = integer(&item,"oi_type");
            let amount: Decimal = ["oi_net","oi_extra","oi_carriage","oi_vat","oi_discount","oi_e_vat","oi_deduct_amt","oi_deduct_vat","oi_c_vat"].iter().map(|column| decimal(&item,column)).sum();
            let paid = decimal(&item,"oi_paid") * if kind == 3 { -Decimal::ONE } else { Decimal::ONE };
            let balance = if matches!(kind,2|3) { amount-paid } else { Decimal::ZERO };
            if matches!(kind,2|3) {
                let age = integer(system,"run_date")-integer(&item,"oi_date");
                ageing[if age<30 {0} else if age<60 {1} else if age<90 {2} else {3}] += balance;
            }
            let description = match kind {1=>"Receipt".into(),2=>format!("Goods - {}",text(&item,"oi_description").split("  ").next().unwrap_or("")),3=>format!("CN.Re Inv -{:08}",integer(&item,"oi_cr")),5=>"Payment".into(),6=>"Journal Payment".into(),_=>String::new()};
            let date = runtime::day(integer(&item,"oi_date"));
            let iso_date = date.as_str().map(|date| format!("{}-{}-{}",&date[6..],&date[3..5],&date[..2]));
            let description: String = description.chars().take(19).collect();
            // The terminal driver reads only rows containing an invoice number and an unobstructed date.
            if !matches!(kind,5|6) && integer(&item,"oi_invoice") != 0 && text(&item,"oi_hold_flag").trim().is_empty() {
                displayed.push(json!({"number":integer(&item,"oi_invoice"),"date":iso_date,"description":description.trim_end(),"invoiced":money(amount),"paid":money(if kind==1 {amount} else {paid}),"balance":money(balance)}));
            }
        }
        let mut unposted = Decimal::ZERO;
        if integer(system,"s_flag_i") == 1 {
            for invoice in runtime::rows(connection,"SELECT * FROM invoice.invoice_header WHERE ih_nos=? AND ih_check=? AND ih_test=0 AND ih_status!='z' AND ih_type NOT IN (1,4)",&[SqlValue::Text(key[..6].into()),SqlValue::Integer(key[6..].parse().unwrap_or(0))])? {
                let amount = ["ih_net","ih_extra","ih_carriage","ih_vat","ih_discount","ih_e_vat","ih_c_vat","ih_deduct_amt","ih_deduct_vat"].iter().map(|column| decimal(&invoice,column)).sum::<Decimal>();
                unposted += if integer(&invoice,"ih_type")==3 { -amount } else { amount };
            }
        }
        let year_to_date: Decimal = ["turnover_q1","turnover_q2","turnover_q3","turnover_q4"].iter().map(|column| decimal(&row,column)).sum();
        let unapplied = decimal(&row,"sales_unapplied");
        Ok(Json(json!({"balance":money(decimal(&row,"sales_current")),"yearToDate":year_to_date.trunc().normalize().to_string(),"unapplied":if unapplied==Decimal::ZERO {Value::Null} else {money(unapplied)},"creditLimit":integer(&row,"sales_limit").to_string(),"unposted":if unposted==Decimal::ZERO {Value::Null} else {money(unposted)},"openItems":displayed,"ageing":{"current":money(ageing[0]),"days30":money(ageing[1]),"days60":money(ageing[2]),"days90":money(ageing[3]),"outstanding":money(ageing.iter().copied().sum()),"openItems":item_count}})))
    })
}
