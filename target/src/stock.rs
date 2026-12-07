//! Stock forms, movements, audit, reports, cycle close and business dates.
use crate::{
    runtime::{self, AppState, Error, Record, Result, integer, text},
    stock_print, web,
};
use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use chrono::{Datelike, NaiveDate};
use rusqlite::{Connection, types::Value as SqlValue};
use rust_decimal::{Decimal, RoundingStrategy};
use serde_json::{Value, json};
use std::{str::FromStr, sync::Arc};

pub const TEXT_FIELDS: &[(&str, &str, usize)] = &[
    ("stockNumber", "stock_key", 13),
    ("abbrev", "stock_abrev_key", 7),
    ("description", "stock_desc", 32),
    ("location", "stock_location", 10),
    ("supplier1", "stock_supplier_p1", 7),
    ("supplier2", "stock_supplier_p2", 7),
    ("supplier3", "stock_supplier_p3", 7),
    ("salesAnalysisCode", "", 2),
    ("purchaseAnalysisCode", "", 2),
];
pub const NUM_FIELDS: &[(&str, &str)] = &[
    ("quantityHeld", "stock_held"),
    ("reorderPoint", "stock_reorder_pnt"),
    ("reorderQuantity", "stock_std_reorder"),
    ("onOrder", "stock_on_order"),
    ("backOrdered", "stock_back_ordered"),
    ("salesOrdersOutstanding", "stock_pre_sales"),
];
pub const MONEY_FIELDS: &[(&str, &str, usize, u32)] = &[
    ("retailPrice", "stock_retail", 7, 2),
    ("averageCost", "stock_cost", 7, 4),
    ("stockValue", "stock_value", 9, 2),
];
fn refusal(message: &str) -> Error {
    Error::refusal(message.split_whitespace().next().unwrap_or(""), message)
}
pub fn number(row: &Record, field: &str) -> Decimal {
    row.get(field)
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| v.to_string())
        })
        .and_then(|v| Decimal::from_str(&v).ok())
        .unwrap_or_default()
}
pub fn trunc(value: Decimal, places: u32) -> Decimal {
    value.round_dp_with_strategy(places, RoundingStrategy::ToZero)
}
fn money(row: &mut Record, field: &str, value: Decimal, places: usize) {
    row.insert(
        field.into(),
        json!(format!("{:.*}", places, trunc(value, places as u32))),
    );
}
fn numeric(value: &Value, digits: usize, places: u32, signed: bool) -> Result<Decimal> {
    let raw = value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string());
    let unsigned = if signed {
        raw.strip_prefix('-').unwrap_or(&raw)
    } else {
        &raw
    };
    let parts: Vec<_> = unsigned.split('.').collect();
    if parts.len() > 2
        || parts[0].is_empty()
        || parts[0].len() > digits
        || !parts[0].bytes().all(|b| b.is_ascii_digit())
        || (parts.len() == 2
            && (places == 0
                || parts[1].is_empty()
                || parts[1].len() > places as usize
                || !parts[1].bytes().all(|b| b.is_ascii_digit())))
    {
        return Err(Error::validation("Invalid numeric field"));
    }
    Decimal::from_str(&raw).map_err(|_| Error::validation("Invalid numeric field"))
}
fn validate(input: &Record, op: &str) -> Result<()> {
    for (field, value) in input {
        let width = match (op, field.as_str()) {
            ("create" | "amend", name) => TEXT_FIELDS
                .iter()
                .find(|(f, _, _)| *f == name)
                .map(|(_, _, w)| *w),
            ("renumber", "newStockNumber") => Some(13),
            ("renumber", "newAbbrev") => Some(7),
            ("add" | "deduct" | "order", "item") => Some(13),
            ("report", "fromStockNumber" | "toStockNumber") => Some(13),
            ("report", "fromAbbrev" | "toAbbrev") => Some(7),
            ("report", "selection") => Some(20),
            _ => None,
        };
        if let Some(width) = width {
            if !value.as_str().is_some_and(|v| runtime::ascii(v, width)) {
                return Err(Error::validation(&format!("Invalid {field}")));
            }
            if op == "amend" && field == "stockNumber" {
                return Err(Error::validation("Unknown field stockNumber"));
            }
        } else if (matches!(op, "create" | "amend") && NUM_FIELDS.iter().any(|(f, _)| *f == field))
            || (op == "order" && matches!(field.as_str(), "onOrder" | "backOrdered"))
            || (matches!(op, "add" | "deduct") && field == "quantity")
        {
            numeric(value, 6, 0, matches!(op, "add" | "deduct"))?;
        } else if matches!(op, "create" | "amend")
            && MONEY_FIELDS.iter().any(|(f, _, _, _)| *f == field)
        {
            let (_, _, digits, places) = MONEY_FIELDS
                .iter()
                .find(|(f, _, _, _)| *f == field)
                .unwrap();
            numeric(value, *digits, *places, false)?;
        } else if op == "add" && field == "unitCost" {
            numeric(value, 6, 2, false)?;
        } else if (matches!(op, "create" | "amend" | "order")
            && matches!(field.as_str(), "dateOrdered" | "dateDue"))
            || (op == "date" && field == "date")
        {
            if !value.as_str().is_some_and(|v| {
                v.is_empty()
                    || (v.len() == 10
                        && v.bytes().enumerate().all(|(i, b)| {
                            if i == 4 || i == 7 {
                                b == b'-'
                            } else {
                                b.is_ascii_digit()
                            }
                        }))
            }) {
                return Err(Error::validation("Invalid date field"));
            }
        } else if (matches!(op, "create" | "amend") && field == "servicesOnly")
            || (op == "period" && field == "clearAudit")
            || (op == "cycle" && matches!(field.as_str(), "clearPeriod" | "clearYear"))
        {
            if !value.is_boolean() {
                return Err(Error::validation("Expected boolean"));
            }
        } else {
            return Err(Error::validation(&format!("Unknown field {field}")));
        }
    }
    Ok(())
}
pub fn date_number(date: &str) -> Option<i64> {
    let parsed = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    if parsed.year() < 1601 || parsed.year() > 9999 {
        return None;
    }
    Some((parsed - NaiveDate::from_ymd_opt(1600, 12, 31)?).num_days())
}
pub fn iso_day(day: i64) -> Value {
    if day == 0 {
        return Value::Null;
    }
    NaiveDate::from_ymd_opt(1600, 12, 31)
        .and_then(|base| base.checked_add_signed(chrono::Duration::days(day)))
        .map(|date| json!(date.format("%Y-%m-%d").to_string()))
        .unwrap_or(Value::Null)
}
pub fn display_day(day: i64) -> String {
    runtime::day(day).as_str().unwrap_or("").to_string()
}
fn nullable(value: &str) -> Value {
    if value.is_empty() {
        Value::Null
    } else {
        json!(value)
    }
}
pub fn form(row: &Record) -> Value {
    let mut out = Record::new();
    for (field, column, _) in TEXT_FIELDS {
        if column.is_empty() {
            continue;
        }
        let value = text(row, column);
        out.insert(
            (*field).into(),
            if field.starts_with("supplier") {
                nullable(value)
            } else {
                json!(value)
            },
        );
    }
    for (name, prefix) in [("salesAnalysisCode", "sa"), ("purchaseAnalysisCode", "pa")] {
        out.insert(
            name.into(),
            nullable(&format!(
                "{}{}",
                text(row, &format!("stock_{prefix}_first")),
                text(row, &format!("stock_{prefix}_second"))
            )),
        );
    }
    out.insert(
        "servicesOnly".into(),
        json!(text(row, "stock_services_flag") == "Y"),
    );
    for (field, column) in NUM_FIELDS {
        out.insert((*field).into(), json!(integer(row, column)));
    }
    for (field, column, _, places) in MONEY_FIELDS {
        out.insert(
            (*field).into(),
            json!(format!("{:.*}", *places as usize, number(row, column))),
        );
    }
    out.insert(
        "lastCost".into(),
        json!(text(row, "stock_last_actual_cost")),
    );
    out.insert(
        "dateOrdered".into(),
        iso_day(integer(row, "stock_order_date")),
    );
    out.insert("dateDue".into(), iso_day(integer(row, "stock_order_due")));
    out.insert("periodAdditions".into(), json!(integer(row, "stock_adds")));
    out.insert(
        "periodDeductions".into(),
        json!(integer(row, "stock_deducts")),
    );
    out.insert("history".into(),json!((1..=12).map(|m|json!({"month":m,"additions":integer(row,&format!("stock_td_adds__{m:02}")),"deductions":integer(row,&format!("stock_td_deds__{m:02}"))})).collect::<Vec<_>>()));
    Value::Object(out)
}
fn attached(c: &Connection, name: &str) -> bool {
    c.prepare("PRAGMA database_list")
        .and_then(|mut s| {
            s.query_map([], |r| r.get::<_, String>(1))
                .map(|rs| rs.filter_map(std::result::Result::ok).any(|n| n == name))
        })
        .unwrap_or(false)
}
fn attach(c: &Connection, s: &AppState, name: &str, write: bool) -> Result<()> {
    if attached(c, name) {
        runtime::require_store(&s.data.join(format!("{name}.db")), write)
    } else {
        runtime::attach(c, &s.data, name, write)
    }
}
fn stock_store(c: &Connection, s: &AppState, write: bool, op: &str) -> Result<()> {
    attach(c, s, "stockctl", write).map_err(|e| match op {
        "create" => e,
        "amend" | "delete" | "renumber" | "get" | "list" => {
            refusal("ST106 Stock File not found, nothing to do / S-045 Press Return For Menu")
        }
        "report" => refusal("ST301 Stock File not found 35 / S-045 Press Return For Menu"),
        "cycle" => refusal("ST401 Stock File not found 42 / S-045 Press Return For Menu"),
        _ => refusal("ST201 Stock File not found 42 / S-045 Press Return For Menu"),
    })
}
fn find(c: &Connection, key: &str, movement: bool) -> Result<Record> {
    let key = key.trim_end().to_ascii_uppercase();
    if key.is_empty() {
        return Err(Error::refusal("NO_ITEM", ""));
    }
    let column = if movement && key.len() <= 7 {
        "stock_abrev_key"
    } else {
        "stock_key"
    };
    runtime::one(
        c,
        &format!("SELECT * FROM stockctl.stockctl WHERE {column}=?"),
        &[SqlValue::Text(key.clone())],
    )?
    .ok_or_else(|| {
        if movement {
            if key.len() <= 7 {
                refusal("ST203 Abbreviated Stock number not present")
            } else {
                refusal("ST214 Stock Number not found")
            }
        } else {
            Error::refusal("ITEM_NOT_FOUND", "")
        }
    })
}
fn all(c: &Connection, abbrev: bool) -> Result<Vec<Record>> {
    runtime::rows(
        c,
        &format!(
            "SELECT * FROM stockctl.stockctl ORDER BY {}",
            if abbrev {
                "stock_abrev_key"
            } else {
                "stock_key"
            }
        ),
        &[],
    )
}
/// Display the stock form or its browser page.
pub async fn get(
    State(state): State<Arc<AppState>>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Response {
    let answer = (|| {
        runtime::validate_code(&key, 13)?;
        state.stock_enquiry(&headers, |c, _| {
            stock_store(c, &state, true, "get")?;
            Ok(form(&find(c, &key, false)?))
        })
    })();
    if web::wants_html(&headers) {
        web::stock_record(answer).into_response()
    } else {
        answer.map(Json).into_response()
    }
}
/// Browse stock in primary-key order.
pub async fn list(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Result<Json<Value>> {
    state.stock_enquiry(&headers, |c, _| {
        stock_store(c, &state, true, "list")?;
        Ok(Json(
            json!({"items":all(c,false)?.iter().map(form).collect::<Vec<_>>()}),
        ))
    })
}
fn empty_stock(c: &Connection) -> Result<Record> {
    let cols = runtime::rows(c, "PRAGMA stockctl.table_info(stockctl)", &[])?;
    let mut row = Record::new();
    for col in cols {
        let name = text(&col, "name");
        row.insert(
            name.into(),
            if text(&col, "type") == "INTEGER" {
                json!(0)
            } else {
                json!("")
            },
        );
    }
    for (_, column, _, places) in MONEY_FIELDS {
        row.insert(
            (*column).into(),
            json!(format!("{:.*}", *places as usize, 0.0)),
        );
    }
    row.insert("stock_last_actual_cost".into(), json!("0.00"));
    row.insert("stock_services_flag".into(), json!("N"));
    Ok(row)
}
fn edit(c: &Connection, system: &Record, row: &mut Record, input: &Record) -> Result<()> {
    for (field, column, _) in TEXT_FIELDS {
        if column.is_empty() {
            continue;
        }
        if let Some(value) = input.get(*field) {
            let value = value.as_str().unwrap_or("").trim_end();
            row.insert(
                (*column).into(),
                json!(if matches!(
                    *field,
                    "stockNumber" | "abbrev" | "supplier1" | "supplier2" | "supplier3"
                ) {
                    value.to_ascii_uppercase()
                } else {
                    value.to_string()
                }),
            );
        }
    }
    for (field, column) in NUM_FIELDS {
        if let Some(value) = input.get(*field) {
            row.insert(
                (*column).into(),
                json!(numeric(value, 6, 0, false)?.mantissa() as i64),
            );
        }
    }
    for (field, column, _, places) in MONEY_FIELDS {
        if let Some(value) = input.get(*field) {
            money(
                row,
                column,
                numeric(value, 9, *places, false)?,
                *places as usize,
            );
        }
    }
    for (field, prefix, ledger) in [
        ("purchaseAnalysisCode", "pa", "P"),
        ("salesAnalysisCode", "sa", "S"),
    ] {
        if let Some(value) = input.get(field) {
            let code = value.as_str().unwrap_or("").trim_end().to_ascii_lowercase();
            row.insert(
                format!("stock_{prefix}_system"),
                json!(if code.is_empty() { "" } else { ledger }),
            );
            row.insert(
                format!("stock_{prefix}_first"),
                json!(code.get(..1).unwrap_or("")),
            );
            row.insert(
                format!("stock_{prefix}_second"),
                json!(code.get(1..).unwrap_or("")),
            );
        }
    }
    for suffix in ["p1", "p2", "p3"] {
        let column = format!("stock_supplier_{suffix}");
        let mut key = text(row, &column).to_string();
        if !key.is_empty() && key.len() < 7 {
            key = crate::customers::checked_code(&key)
                .ok_or_else(|| refusal("ST103 Abbreviated Stock number Invalid"))?;
            row.insert(column, json!(key));
        }
        if !key.is_empty()
            && runtime::one(
                c,
                "SELECT * FROM purchled.purchled WHERE purch_key=?",
                &[SqlValue::Text(key)],
            )?
            .is_none()
        {
            return Err(refusal("ST101 Supplier not found"));
        }
    }
    for (prefix, ledger, message) in [
        ("pa", "P", "ST111 Cannot find Purchase Ledger Analysis Code"),
        ("sa", "S", "ST110 Cannot find Sales Ledger Analysis Code"),
    ] {
        let first = text(row, &format!("stock_{prefix}_first"));
        let second = text(row, &format!("stock_{prefix}_second"));
        if !first.is_empty()
            && runtime::one(
                c,
                "SELECT * FROM analysis.analysis WHERE pa_system=? AND pa_first=? AND pa_second=?",
                &[
                    SqlValue::Text(ledger.into()),
                    SqlValue::Text(first.into()),
                    SqlValue::Text(second.into()),
                ],
            )?
            .is_none()
        {
            return Err(refusal(message));
        }
    }
    for (field, column) in [
        ("dateOrdered", "stock_order_date"),
        ("dateDue", "stock_order_due"),
    ] {
        if let Some(value) = input.get(field) {
            let value = value.as_str().unwrap_or("");
            let day = if value.is_empty() {
                0
            } else {
                date_number(value).ok_or_else(|| refusal("ST005 Invalid Date"))?
            };
            row.insert(column.into(), json!(day));
        }
    }
    if let Some(value) = input.get("servicesOnly") {
        row.insert(
            "stock_services_flag".into(),
            json!(if value.as_bool() == Some(true) {
                "Y"
            } else {
                "N"
            }),
        );
    }
    if integer(system, "stk_averaging") == 1
        && number(row, "stock_value").is_zero()
        && !number(row, "stock_cost").is_zero()
        && integer(row, "stock_held") != 0
    {
        let value = trunc(
            number(row, "stock_cost") * Decimal::from(integer(row, "stock_held")),
            2,
        ) % Decimal::from(1_000_000_000);
        money(row, "stock_value", value, 2);
    }
    if text(row, "stock_services_flag") == "Y" {
        for col in [
            "stock_construct_bundle",
            "stock_under_construction",
            "stock_work_in_progress",
            "stock_reorder_pnt",
            "stock_std_reorder",
            "stock_back_ordered",
            "stock_on_order",
            "stock_pre_sales",
            "stock_order_due",
            "stock_order_date",
        ] {
            row.insert(col.into(), json!(0));
        }
        row.insert("stock_construct_item".into(), json!(""));
        row.insert("stock_value".into(), json!("0.00"));
    }
    Ok(())
}
fn maintenance_stores(c: &Connection, state: &AppState, op: &str) -> Result<()> {
    attach(c, state, "purchled", false).map_err(|_| {
        refusal(if op == "create" {
            "ST104 Purchase Ledger not yet set up, Aborting / S-045 Press Return For Menu"
        } else {
            "ST105 Purchase Ledger File not found, Aborting / S-045 Press Return For Menu"
        })
    })?;
    stock_store(c, state, true, op)?;
    attach(c, state, "analysis", false).map_err(|_| {
        refusal("ST112 Analysis File not found, Aborting / S-045 Press Return For Menu")
    })
}
/// Create an item with supplier and analysis validation.
pub async fn create(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    validate(&input, "create")?;
    state.stock(&headers, |c, system| {
        maintenance_stores(c, &state, "create")?;
        runtime::atomic(c, || {
            let key = text(&input, "stockNumber").trim_end().to_ascii_uppercase();
            let abbrev = text(&input, "abbrev").trim_end().to_ascii_uppercase();
            if key.is_empty() {
                return Err(Error::refusal("NO_ITEM", ""));
            }
            if abbrev.is_empty() {
                return Err(refusal("ST102 Abbreviated Stock number Must be present"));
            }
            if runtime::one(
                c,
                "SELECT stock_key FROM stockctl.stockctl WHERE stock_key=?",
                &[SqlValue::Text(key)],
            )?
            .is_some()
            {
                return Err(refusal("ST113 Abbreviated Stock Number is already on file"));
            }
            if runtime::one(
                c,
                "SELECT stock_key FROM stockctl.stockctl WHERE stock_abrev_key=?",
                &[SqlValue::Text(abbrev)],
            )?
            .is_some()
            {
                return Err(refusal("ST116 Stock Number is already on file"));
            }
            let mut row = empty_stock(c)?;
            edit(c, system, &mut row, &input)?;
            runtime::save(c, "stockctl.stockctl", &row, true, "stock_key")?;
            Ok(Json(form(&row)))
        })
    })
}
/// Amend a form without changing accumulated history.
pub async fn amend(
    State(state): State<Arc<AppState>>,
    Path(key): Path<String>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    validate(&input, "amend")?;
    runtime::validate_code(&key, 13)?;
    state.stock(&headers, |c, system| {
        maintenance_stores(c, &state, "amend")?;
        runtime::atomic(c, || {
            let mut row =
                find(c, &key, false).map_err(|_| refusal("ST114 Stock Number not found"))?;
            edit(c, system, &mut row, &input)?;
            runtime::save(c, "stockctl.stockctl", &row, false, "stock_key")?;
            Ok(Json(form(&row)))
        })
    })
}
/// Delete only items with no held or ordered quantity.
pub async fn delete(
    State(state): State<Arc<AppState>>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    runtime::validate_code(&key, 13)?;
    state.stock(&headers, |c, _| {
        stock_store(c, &state, true, "delete")?;
        runtime::atomic(c, || {
            let row = find(c, &key, false).map_err(|_| refusal("ST114 Stock Number not found"))?;
            if ["stock_held", "stock_on_order", "stock_back_ordered"]
                .iter()
                .any(|f| integer(&row, f) != 0)
            {
                return Err(refusal(
                    "ST107 Cannot Delete record as non zero values exist",
                ));
            }
            c.execute(
                "DELETE FROM stockctl.stockctl WHERE stock_key=?",
                [text(&row, "stock_key")],
            )?;
            Ok(Json(Value::Null))
        })
    })
}
/// Atomically replace both keys while retaining the entire record.
pub async fn renumber(
    State(state): State<Arc<AppState>>,
    Path(key): Path<String>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    validate(&input, "renumber")?;
    runtime::validate_code(&key, 13)?;
    state.stock(&headers, |c, _| {
        stock_store(c, &state, true, "renumber")?;
        runtime::atomic(c, || {
            let mut row =
                find(c, &key, false).map_err(|_| refusal("ST114 Stock Number not found"))?;
            if integer(&row, "stock_on_order") != 0 || integer(&row, "stock_back_ordered") != 0 {
                return Err(refusal(
                    "ST109 Cannot Renumber record as Order values exist",
                ));
            }
            let new = text(&input, "newStockNumber")
                .trim_end()
                .to_ascii_uppercase();
            let abbrev = text(&input, "newAbbrev").trim_end().to_ascii_uppercase();
            if new.is_empty() {
                return Err(Error::refusal("NO_ITEM", ""));
            }
            if abbrev.is_empty() {
                return Err(refusal("ST102 Abbreviated Stock number Must be present"));
            }
            if runtime::one(
                c,
                "SELECT stock_key FROM stockctl.stockctl WHERE stock_key=? OR stock_abrev_key=?",
                &[SqlValue::Text(new.clone()), SqlValue::Text(abbrev.clone())],
            )?
            .is_some()
            {
                return Err(refusal("ST117 Stock Number/Abrev No. is already on file"));
            }
            c.execute(
                "DELETE FROM stockctl.stockctl WHERE stock_key=?",
                [text(&row, "stock_key")],
            )?;
            row.insert("stock_key".into(), json!(new));
            row.insert("stock_abrev_key".into(), json!(abbrev));
            runtime::save(c, "stockctl.stockctl", &row, true, "stock_key")?;
            Ok(Json(form(&row)))
        })
    })
}
fn movement_stores(c: &Connection, state: &AppState, system: &Record, write: bool) -> Result<()> {
    stock_store(c, state, true, "movement")?;
    if integer(system, "stk_audit_used") == 1 {
        attach(c, state, "staudit", write).map_err(|_| {
            let status = if state.data.join("staudit.db").exists() {
                "37"
            } else {
                "05"
            };
            refusal(&format!(
                "ST202 Audit File not found {status} / S-045 Press Return For Menu"
            ))
        })?;
    }
    Ok(())
}
async fn movement(
    state: Arc<AppState>,
    headers: HeaderMap,
    input: Record,
    add: bool,
) -> Result<Json<Value>> {
    validate(&input, if add { "add" } else { "deduct" })?;
    state.stock(&headers, |connection, system| {
        movement_stores(connection, &state, system, true)?;
        stock_print::empty(&state.data)?;
        let result = runtime::atomic(connection, || {
            connection.execute("UPDATE system SET file_status__10=1 WHERE slot=1", [])?;
            let mut row = find(connection, text(&input, "item"), true)?;
            let quantity = number(&input, "quantity").mantissa() as i64;
            if add && text(&row, "stock_services_flag") == "Y" {
                return Err(refusal("ST217 Services only Product"));
            }
            if quantity == 0 { return Err(Error::refusal("ZERO_QUANTITY", "")); }
            if quantity.abs() > 999998 { return Err(refusal("ST204 Quantity cannot equal or exceed 999,999")); }
            let held = integer(&row, "stock_held");
            if (add || quantity < 0) && held + quantity.abs() > 999999 {
                return Err(refusal("ST205 Quantity in Stock cannot exceed 999,999"));
            }
            let new_held = held + if add { quantity } else { -quantity };
            if new_held < 0 { return Err(refusal("ST206 Quantity in Stock cannot be less than zero")); }
            if !add && text(&row, "stock_services_flag") == "Y" {
                return Err(refusal("ST217 Services only Product"));
            }
            let cost = if add { number(&input, "unitCost") } else { number(&row, "stock_cost") };
            if add && cost.is_zero() { return Err(Error::refusal("UNIT_COST_REQUIRED", "")); }
            let value = trunc(Decimal::from(quantity) * cost * Decimal::from(if add { 1 } else { -1 }), 2);
            let mut audit = json!({
                "audit_type": if add {1} else {2}, "audit_invoice_po": 0,
                "audit_cr_for_invoice": 0, "audit_stock_key": row["stock_key"],
                "audit_desc": row["stock_desc"], "audit_process_date": display_day(integer(system,"run_date")),
                "audit_reverse_transaction": if quantity < 0 {1} else {0},
                "audit_transaction_qty": quantity, "audit_unit_cost": format!("{cost:.4}"),
                "audit_stock_value_change": format!("{value:.2}"), "audit_no": integer(system,"stk_audit_no")
            }).as_object().unwrap().clone();
            if integer(system, "stk_audit_used") == 1 {
                let ordinal: i64 = connection.query_row("SELECT coalesce(max(ordinal),0)+1 FROM staudit.staudit", [], |record| record.get(0))?;
                audit.insert("ordinal".into(), json!(ordinal));
                runtime::save(connection, "staudit.staudit", &audit, true, "ordinal")?;
                connection.execute("UPDATE system SET stk_activity_rep_run=0 WHERE slot=1", [])?;
            }
            let old_row = row.clone();
            row.insert("stock_held".into(), json!(new_held));
            if add {
                let old_value = trunc(Decimal::from(held + integer(&row,"stock_work_in_progress")) * number(&row,"stock_cost"), 2);
                let new_value = (old_value + value).min(Decimal::from_str("99999999.99").unwrap());
                let new_cost = if new_held == 0 { Decimal::ZERO } else {
                    (new_value / Decimal::from(new_held)).round_dp_with_strategy(4, RoundingStrategy::MidpointAwayFromZero)
                };
                money(&mut row, "stock_last_actual_cost", cost, 2);
                money(&mut row, "stock_cost", new_cost, 4);
                money(&mut row, "stock_value", new_value, 2);
                let back = (integer(&row,"stock_back_ordered") + integer(&row,"stock_on_order") - quantity.abs()).max(0);
                row.insert("stock_on_order".into(), json!(0));
                row.insert("stock_back_ordered".into(), json!(back));
                if back == 0 {
                    row.insert("stock_order_date".into(), json!(0));
                    row.insert("stock_order_due".into(), json!(0));
                }
            } else {
                let value = trunc(Decimal::from(new_held + integer(&row,"stock_work_in_progress")) * cost, 2);
                money(&mut row, "stock_value", value, 2);
            }
            let month = iso_day(integer(system,"run_date")).as_str()
                .and_then(|value| NaiveDate::parse_from_str(value,"%Y-%m-%d").ok()).map(|date| date.month()).unwrap_or(1);
            for field in [if add {"stock_adds".to_string()} else {"stock_deducts".to_string()}, format!("stock_td_{}__{month:02}", if add {"adds"} else {"deds"})] {
                // An unsigned COBOL receiving field loses the sign, rather than wrapping negative totals.
                let count = (integer(&row,&field) + quantity).abs() % 100_000_000;
                row.insert(field, json!(count));
            }
            runtime::save(connection,"stockctl.stockctl",&row,false,"stock_key")?;
            Ok((json!({"stockNumber":text(&row,"stock_key"),"quantity":quantity,"unitCost":format!("{cost:.4}"),"valueChange":format!("{value:.2}"),"item":form(&row)}),old_row,audit))
        });
        let (answer, old_row, audit) = match result {
            Ok(answer) => answer,
            Err(error) => {
                if matches!(error.code.as_str(), "ZERO_QUANTITY" | "UNIT_COST_REQUIRED" | "NO_ITEM" | "ST203" | "ST204" | "ST205" | "ST206" | "ST214" | "ST217") {
                    connection.execute("UPDATE system SET file_status__10=1 WHERE slot=1", [])?;
                }
                return Err(error);
            }
        };
        stock_print::movement(&state.data,system,&old_row,&audit,if add {"add"} else {"deduct"})?;
        Ok(Json(answer))
    })
}
/// Receive stock and recompute its weighted average cost.
pub async fn addition(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    movement(state, headers, runtime::body(body)?, true).await
}
/// Deduct stock at its current average cost.
pub async fn deduction(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    movement(state, headers, runtime::body(body)?, false).await
}
/// Maintain ordered quantities and dates without changing stock held.
pub async fn order(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    validate(&input, "order")?;
    state.stock(&headers, |c, system| {
        movement_stores(c, &state, system, true)?;
        c.execute("UPDATE system SET file_status__10=1 WHERE slot=1", [])?;
        stock_print::empty(&state.data)?;
        runtime::atomic(c, || {
            let mut row = find(c, text(&input, "item"), true)?;
            if text(&row, "stock_services_flag") == "Y" {
                return Err(refusal("ST217 Services only Product"));
            }
            let qty = if input.contains_key("onOrder") {
                number(&input, "onOrder").mantissa() as i64
            } else {
                integer(&row, "stock_on_order")
            };
            if qty == 0 {
                return Err(Error::refusal("ZERO_QUANTITY", ""));
            }
            if qty >= 999999 {
                return Err(refusal("ST204 Quantity cannot equal or exceed 999,999"));
            }
            row.insert("stock_on_order".into(), json!(qty));
            for (field, column) in [
                ("dateOrdered", "stock_order_date"),
                ("dateDue", "stock_order_due"),
            ] {
                if let Some(value) = input.get(field) {
                    let value = value.as_str().unwrap_or("");
                    let day = if value.is_empty() {
                        0
                    } else {
                        date_number(value).ok_or_else(|| refusal("ST005 Invalid Date"))?
                    };
                    row.insert(column.into(), json!(day));
                }
            }
            if input.contains_key("backOrdered") {
                let qty = number(&input, "backOrdered").mantissa() as i64;
                if qty >= 999999 {
                    return Err(refusal("ST204 Quantity cannot equal or exceed 999,999"));
                }
                row.insert("stock_back_ordered".into(), json!(qty));
            }
            runtime::save(c, "stockctl.stockctl", &row, false, "stock_key")?;
            let audit = json!({"audit_transaction_qty":qty})
                .as_object()
                .unwrap()
                .clone();
            stock_print::movement(&state.data, system, &row, &audit, "order")?;
            Ok(Json(form(&row)))
        })
    })
}
fn audit_rows(c: &Connection) -> Result<Vec<Record>> {
    runtime::rows(c, "SELECT * FROM staudit.staudit ORDER BY ordinal", &[])
}
fn audit_date(date: &str) -> Value {
    NaiveDate::parse_from_str(date, "%d/%m/%Y")
        .map(|d| json!(d.format("%Y-%m-%d").to_string()))
        .unwrap_or(Value::Null)
}
/// Read audit records in sequential-file order.
pub async fn audit(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Result<Json<Value>> {
    state.stock_enquiry(&headers,|c,system|{attach(c,&state,"staudit",false)?;let entries=audit_rows(c)?.iter().filter(|r|integer(r,"audit_type")!=0).map(|r|json!({"type":match integer(r,"audit_type"){1=>"addition".to_string(),2=>"deduction".to_string(),kind=>kind.to_string()},"stockNumber":text(r,"audit_stock_key"),"description":text(r,"audit_desc"),"date":audit_date(text(r,"audit_process_date")),"quantity":integer(r,"audit_transaction_qty"),"unitCost":text(r,"audit_unit_cost"),"valueChange":text(r,"audit_stock_value_change"),"reversal":integer(r,"audit_reverse_transaction")==1})).collect::<Vec<_>>();Ok(Json(json!({"batch":integer(system,"stk_audit_no"),"entries":entries})))})
}
/// Print both audit runs and optionally clear records and advance the batch.
pub async fn period_end(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    validate(&input, "period")?;
    let clear = input
        .get("clearAudit")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    state.stock(&headers,|c,system|{movement_stores(c,&state,system,clear)?;runtime::atomic(c,||{let rows=audit_rows(c)?;let mut additions=Vec::new();let mut deductions=Vec::new();let mut add=Decimal::ZERO;let mut ded=Decimal::ZERO;for row in &rows{let kind=integer(row,"audit_type");if kind==0{continue;}let value=number(row,"audit_stock_value_change");let mut out=json!({"date":audit_date(text(row,"audit_process_date")),"stockNumber":text(row,"audit_stock_key"),"description":text(row,"audit_desc"),"quantity":integer(row,"audit_transaction_qty"),"valueChange":format!("{value:.2}")});if kind==1||kind==4{add+=value;out["unitCost"]=json!(format!("{:.2}",trunc(number(row,"audit_unit_cost"),2)));additions.push(out);}else{ded+=value;deductions.push(out);}}stock_print::period(&state.data,system,&rows,add,ded)?;c.execute("UPDATE system SET stk_activity_rep_run=1,file_status__10=1 WHERE slot=1",[])?;if clear{c.execute("DELETE FROM staudit.staudit",[])?;c.execute("UPDATE system SET stk_audit_no=CASE WHEN stk_audit_no>=99999 THEN 1 ELSE stk_audit_no+1 END WHERE slot=1",[])?;}Ok(Json(json!({"batch":integer(system,"stk_audit_no"),"additions":additions,"deductions":deductions,"totalAdditions":format!("{add:.2}"),"totalDeductions":format!("{ded:.2}"),"netChange":format!("{:.2}",add+ded),"auditCleared":clear})))})})
}
pub fn year_totals(row: &Record) -> (i64, i64) {
    (
        (1..=12)
            .map(|m| integer(row, &format!("stock_td_adds__{m:02}")))
            .sum(),
        (1..=12)
            .map(|m| integer(row, &format!("stock_td_deds__{m:02}")))
            .sum(),
    )
}
/// Print valuation, reorder or activity using the requested key range.
pub async fn report(
    State(state): State<Arc<AppState>>,
    Path(kind): Path<String>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    validate(&input, "report")?;
    if !matches!(kind.as_str(), "valuation" | "reorder" | "activity") {
        return Err(Error::validation("Unknown report"));
    }
    state.stock(&headers,|c,system|{stock_store(c,&state,false,"report")?;let from=text(&input,"fromStockNumber").to_ascii_uppercase();let to=text(&input,"toStockNumber").to_ascii_uppercase();let low=text(&input,"fromAbbrev").to_ascii_uppercase();let high=text(&input,"toAbbrev").to_ascii_uppercase();let partial=!from.is_empty()||!to.is_empty()||!low.is_empty()||!high.is_empty();
        let error=if(!from.is_empty()||!to.is_empty())&&(!low.is_empty()||!high.is_empty()){Some("ST304 You cannot specify both Stock AND Abrev numbers")}else if !from.is_empty()&&!to.is_empty()&&from>to{Some("ST307 Stock From MUST be less than Stock To")}else if !low.is_empty()&&!high.is_empty()&&low>high{Some("ST308 Abrev From MUST be less than Abrev To")}else{None};if let Some(message)=error{return Err(refusal(&format!("{message} / S-015 Press Return To Continue")));}
        let ab=(!low.is_empty()||!high.is_empty())||!partial;let mut rows=all(c,ab)?;stock_print::empty(&state.data)?;
        if !from.is_empty()&&!rows.iter().any(|r|text(r,"stock_key")>=from.as_str()){return Err(refusal("ST306 Stock Number not found / S-015 Press Return To Continue"));}
        if !low.is_empty()&&!rows.iter().any(|r|text(r,"stock_abrev_key")>=low.as_str()){return Err(refusal("ST305 Abbreviated Stock number not present / S-015 Press Return To Continue"));}
        let upper=if high.is_empty(){String::new()}else{format!("{high}{}","z".repeat(7-high.len()))};let lower=if !low.is_empty()&&low.len()<7{format!("{low:<6}0")}else{low.clone()};let selection=if text(&input,"selection").is_empty(){"all"}else{text(&input,"selection")};if !matches!(selection,"all"|"understocked"|"out-of-stock"|"on-order"|"current-period"|"to-date"){return Err(Error::validation("Invalid selection"));}
        rows.retain(|r|{let key=text(r,"stock_key");let abbrev=text(r,"stock_abrev_key");if(!from.is_empty()&&key<from.as_str())||(!to.is_empty()&&key>to.as_str())||(!lower.is_empty()&&abbrev<lower.as_str())||(!upper.is_empty()&&abbrev>upper.as_str()){return false;}
        if kind=="reorder"{if selection!="all"&&text(r,"stock_services_flag")=="Y"{return false;}match selection{"understocked"=>integer(r,"stock_held")<=integer(r,"stock_reorder_pnt"),"out-of-stock"=>integer(r,"stock_held")==0,"on-order"=>["stock_on_order","stock_back_ordered","stock_order_date","stock_order_due"].iter().any(|f|integer(r,f)!=0),_=>true}}else if kind=="activity"{match selection{"current-period"=>integer(r,"stock_adds")!=0||integer(r,"stock_deducts")!=0,"to-date"=>(1..=12).any(|m|integer(r,&format!("stock_td_adds__{m:02}"))!=0||integer(r,&format!("stock_td_deds__{m:02}"))!=0),_=>true}}else{true}});
        if rows.is_empty()&&partial{return Err(refusal(if ab{"ST303 There were no Abrev Stock numbers within the specified range"}else{"ST302 There were no Stock numbers within the specified range"}));}
        let mut items=Vec::new();let mut total=Decimal::ZERO;for row in &rows{let mut item=json!({"abbrev":text(row,"stock_abrev_key"),"stockNumber":text(row,"stock_key"),"description":text(row,"stock_desc"),"quantityHeld":integer(row,"stock_held")});let object=item.as_object_mut().unwrap();if kind=="valuation"{for(field,column)in[("averageCost","stock_cost"),("lastCost","stock_last_actual_cost"),("stockValue","stock_value"),("retailPrice","stock_retail")]{object.insert(field.into(),json!(text(row,column)));}total+=number(row,"stock_value");}
        else if kind=="reorder"{object.insert("status".into(),nullable(match stock_print::reorder_flag(row){"U"=>"understocked","0"=>"out-of-stock",_=>""}));object.insert("supplier".into(),nullable(text(row,"stock_supplier_p1")));for(field,column)in[("reorderPoint","stock_reorder_pnt"),("reorderQuantity","stock_std_reorder"),("onOrder","stock_on_order"),("backOrdered","stock_back_ordered")]{object.insert(field.into(),json!(integer(row,column)));}object.insert("averageCost".into(),json!(format!("{:.2}",trunc(number(row,"stock_cost"),2))));object.insert("dateOrdered".into(),iso_day(integer(row,"stock_order_date")));object.insert("dateDue".into(),iso_day(integer(row,"stock_order_due")));}
        else{object.insert("description".into(),json!(text(row,"stock_desc").chars().take(28).collect::<String>().trim_end()));object.insert("retailPrice".into(),json!(text(row,"stock_retail")));object.insert("averageCost".into(),json!(format!("{:.2}",trunc(number(row,"stock_cost"),2))));object.insert("stockValue".into(),json!(text(row,"stock_value")));let adds=integer(row,"stock_adds");let deds=integer(row,"stock_deducts");let(ya,yd)=if selection=="all"&&!partial{(0,0)}else{year_totals(row)};for(field,value)in[("periodAdditions",adds),("periodDeductions",deds),("periodNet",adds-deds),("toDateAdditions",ya),("toDateDeductions",yd),("toDateNet",ya-yd)]{object.insert(field.into(),json!(value));}}items.push(item);}
        stock_print::report(&state.data,system,&kind,&input,&rows)?;let mut result=json!({"items":items});if kind=="valuation"{result["totalValue"]=json!(format!("{total:.2}"));}Ok(Json(result))
    })
}
/// Clear period/year counters after the prerequisite audit run.
pub async fn cycle(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    validate(&input, "cycle")?;
    let period = input
        .get("clearPeriod")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let year = input
        .get("clearYear")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    state.stock(&headers, |c, system| {
        if !period && !year {
            return Ok(Json(json!({"clearedPeriod":false,"clearedYear":false})));
        }
        if integer(system, "stk_activity_rep_run") == 0 {
            return Err(Error::refusal(
                "S-045",
                "You have NOT run audit reports / S-045 Press Return For Menu",
            ));
        }
        stock_store(c, &state, true, "cycle")?;
        runtime::atomic(c, || {
            for mut row in all(c, false)? {
                for (field, value) in row.iter_mut() {
                    if (period
                        && matches!(
                            field.as_str(),
                            "stock_adds" | "stock_deducts" | "stock_wip_adds" | "stock_wip_deds"
                        ))
                        || (year && field.starts_with("stock_td_"))
                    {
                        *value = json!(0);
                    }
                }
                runtime::save(c, "stockctl.stockctl", &row, false, "stock_key")?;
            }
            Ok(Json(json!({"clearedPeriod":period,"clearedYear":year})))
        })
    })
}
/// Read the persisted business date.
pub async fn business_date(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    state.stock_enquiry(&headers, |_, system| {
        Ok(Json(json!({"date":iso_day(integer(system,"run_date"))})))
    })
}
/// Validate a Gregorian date and persist its maps04 day number.
pub async fn set_business_date(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    validate(&input, "date")?;
    state.stock(&headers, |c, _| {
        let day = date_number(text(&input, "date")).ok_or_else(|| refusal("ST005 Invalid Date"))?;
        runtime::atomic(c, || {
            c.execute("UPDATE system SET run_date=? WHERE slot=1", [day])?;
            Ok(Json(json!({"date":iso_day(day)})))
        })
    })
}
