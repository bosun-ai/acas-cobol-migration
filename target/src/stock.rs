//! Stock maintenance, movements, audit and reports using atomic SQLite transactions.
use crate::{
    customers::from_days,
    invoices,
    store::{self, Error, Record, Stores, number, text},
};
use chrono::{Datelike, NaiveDate, Utc};
use rust_decimal::{Decimal, RoundingStrategy};
use serde_json::{Value, json};
use std::{path::Path, str::FromStr};
type Result<T> = std::result::Result<T, Error>;
fn put(record: &mut Record, key: &str, value: impl Into<Value>) {
    record.insert(key.into(), value.into());
}
fn dec(raw: &str) -> Decimal {
    Decimal::from_str(raw).unwrap_or_default()
}
fn amount(record: &Record, key: &str) -> Decimal {
    dec(text(record, key))
}
fn fixed(value: Decimal, places: u32) -> String {
    format!(
        "{:.*}",
        places as usize,
        value.round_dp_with_strategy(places, RoundingStrategy::ToZero)
    )
}
// Packed decimal assignments discard excess leading digits without SIZE ERROR.
fn packed(value: Decimal, digits: u32, places: u32) -> Decimal {
    dec(&fixed(value, places)) % Decimal::from(10_i64.pow(digits))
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
fn input(body: &Value, key: &str, default: &str, width: usize) -> Result<String> {
    let Some(value) = body.get(key) else {
        return Ok(default.into());
    };
    let raw = if value.is_null() {
        ""
    } else {
        value.as_str().ok_or_else(Error::validation)?
    };
    if raw.len() > width || !raw.bytes().all(|byte| (32..=126).contains(&byte)) {
        return Err(Error::validation());
    }
    Ok(raw.trim_end().into())
}
fn integer(body: &Value, key: &str, default: i64, signed: bool) -> Result<i64> {
    let Some(value) = body.get(key) else {
        return Ok(default);
    };
    let result = if value.is_null() {
        0
    } else {
        value.as_i64().ok_or_else(Error::validation)?
    };
    if !(-999999..=999999).contains(&result) || (!signed && result < 0) {
        return Err(Error::validation());
    }
    Ok(result)
}
fn money_input(
    body: &Value,
    key: &str,
    default: Decimal,
    digits: usize,
    places: u32,
) -> Result<Decimal> {
    let Some(value) = body.get(key) else {
        return Ok(default);
    };
    let raw = if value.is_null() || value.as_str() == Some("") {
        "0"
    } else {
        value.as_str().ok_or_else(Error::validation)?
    };
    let parts = raw.split('.').collect::<Vec<_>>();
    if parts.len() > 2
        || parts[0].is_empty()
        || parts[0].len() > digits
        || !parts[0].bytes().all(|byte| byte.is_ascii_digit())
        || parts.get(1).is_some_and(|part| {
            part.is_empty()
                || part.len() > places as usize
                || !part.bytes().all(|byte| byte.is_ascii_digit())
        })
    {
        return Err(Error::validation());
    }
    Decimal::from_str(raw).map_err(|_| Error::validation())
}
fn boolean(body: &Value, key: &str, default: bool) -> Result<bool> {
    body.get(key).map_or(Ok(default), |value| {
        value.as_bool().ok_or_else(Error::validation)
    })
}
fn date_input(body: &Value, key: &str, default: i64) -> Result<i64> {
    if body.get(key).is_none() {
        return Ok(default);
    }
    let raw = input(body, key, "", 10)?;
    if raw.is_empty() {
        return Ok(0);
    }
    if raw.len() != 10
        || !raw.bytes().enumerate().all(|(index, byte)| {
            if index == 4 || index == 7 {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
    {
        return Err(Error::validation());
    }
    let day = NaiveDate::parse_from_str(&raw, "%Y-%m-%d")
        .map_err(|_| Error::refusal("ST005", "ST005 Invalid Date"))?;
    Ok((day - NaiveDate::from_ymd_opt(1600, 12, 31).unwrap()).num_days())
}
fn nullable(raw: &str) -> Value {
    if raw.is_empty() {
        Value::Null
    } else {
        json!(raw)
    }
}
fn supplier_key(raw: &str) -> Result<String> {
    if raw.len() == 7 || raw.is_empty() {
        return Ok(raw.into());
    }
    if raw.len() != 6 {
        return Err(Error::refusal(
            "ST103",
            "ST103 Abbreviated Stock number Invalid",
        ));
    }
    let alphabet = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-";
    let mut sum = 0;
    for (index, character) in raw.chars().enumerate() {
        let position = alphabet
            .find(character)
            .ok_or_else(|| Error::refusal("ST103", "ST103 Abbreviated Stock number Invalid"))?;
        sum += (position + 1) * (7 - index);
    }
    Ok(format!("{raw}{}", (11 - sum % 11) % 10))
}
fn iso(day: i64) -> Value {
    if day == 0 {
        Value::Null
    } else {
        json!(from_days(day).to_string())
    }
}
fn uk(day: i64) -> String {
    if day == 0 {
        String::new()
    } else {
        from_days(day).format("%d/%m/%Y").to_string()
    }
}
fn system(stores: &Stores) -> Result<Record> {
    store::rows(&stores.connection, "SELECT * FROM system WHERE slot=1", &[])?
        .pop()
        .ok_or_else(Error::validation)
}
fn find(stores: &Stores, key: &str, abbrev: bool) -> Result<Option<Record>> {
    let column = if abbrev {
        "stock_abrev_key"
    } else {
        "stock_key"
    };
    Ok(store::rows(
        &stores.connection,
        &format!("SELECT * FROM stockctl WHERE {column}=?"),
        &[&key],
    )?
    .pop())
}
fn all(stores: &Stores, order: &str) -> Result<Vec<Record>> {
    store::rows(
        &stores.connection,
        &format!("SELECT * FROM stockctl ORDER BY {order}"),
        &[],
    )
}
fn item_json(record: &Record) -> Value {
    let mut result = json!({"stockNumber":text(record,"stock_key"),"abbrev":text(record,"stock_abrev_key"),"description":text(record,"stock_desc"),"location":text(record,"stock_location"),"servicesOnly":text(record,"stock_services_flag")=="Y","supplier1":nullable(text(record,"stock_supplier_p1")),"supplier2":nullable(text(record,"stock_supplier_p2")),"supplier3":nullable(text(record,"stock_supplier_p3")),"dateOrdered":iso(number(record,"stock_order_date")),"dateDue":iso(number(record,"stock_order_due")),"history":(1..=12).map(|month|json!({"month":month,"additions":number(record,&format!("stock_td_adds__{month:02}")),"deductions":number(record,&format!("stock_td_deds__{month:02}"))})).collect::<Vec<_>>()});
    for (field, column) in COUNTS {
        result[field] = json!(number(record, column));
    }
    for (field, column, _) in MONEY {
        result[field] = json!(text(record, column));
    }
    result["lastCost"] = json!(text(record, "stock_last_actual_cost"));
    result["periodAdditions"] = json!(number(record, "stock_adds"));
    result["periodDeductions"] = json!(number(record, "stock_deducts"));
    for (field, prefix) in [("salesAnalysisCode", "sa"), ("purchaseAnalysisCode", "pa")] {
        result[field] = nullable(&format!(
            "{}{}",
            text(record, &format!("stock_{prefix}_first")),
            text(record, &format!("stock_{prefix}_second"))
        ));
    }
    result
}
const COUNTS: [(&str, &str); 6] = [
    ("quantityHeld", "stock_held"),
    ("reorderPoint", "stock_reorder_pnt"),
    ("reorderQuantity", "stock_std_reorder"),
    ("onOrder", "stock_on_order"),
    ("backOrdered", "stock_back_ordered"),
    ("salesOrdersOutstanding", "stock_pre_sales"),
];
const MONEY: [(&str, &str, u32); 3] = [
    ("retailPrice", "stock_retail", 2),
    ("averageCost", "stock_cost", 4),
    ("stockValue", "stock_value", 2),
];
fn open_write(data: &Path, maintenance: bool, audit: bool) -> Result<Stores> {
    let mut names = vec![
        ("system", true),
        ("stockctl", true),
        ("analysis", true),
        ("value", true),
    ];
    if maintenance {
        names.push(("purchled", false));
    }
    if audit {
        names.push(("staudit", true));
    }
    if maintenance && !data.join("purchled.db").is_file() {
        return Err(Error::refusal(
            "ST104",
            "ST104 Purchase Ledger not yet set up, Aborting / S-045 Press Return For Menu",
        ));
    }
    if !maintenance && Stores::open(data, &[("stockctl", true)]).is_err() {
        return Err(Error::refusal(
            "ST201",
            "ST201 Stock File not found 42 / S-045 Press Return For Menu",
        ));
    }
    let stores = Stores::open(data, &names)?;
    invoices::defaults(&stores.connection)?;
    Ok(stores)
}
fn refused(stores: Stores, code: &str, message: &str) -> Result<Value> {
    // Abandoned entries retain menu-created defaults, but no business mutations.
    stores.finish()?;
    Err(Error::refusal(code, message))
}
fn finish(stores: Stores, sys: &Record) -> Result<()> {
    store::insert(&stores.connection, "system", sys)?;
    stores.finish()
}
fn complete(stores: Stores, sys: &Record, result: Result<Value>) -> Result<Value> {
    // Business validation precedes writes; only menu defaults survive refusals.
    // Store failures instead roll back every attached database.
    if result
        .as_ref()
        .is_err_and(|error| error.code == "STORE_ERROR")
    {
        return result;
    }
    finish(stores, sys)?;
    result
}
/// Read one stock number without requiring writable stores.
pub fn item(data: &Path, key: &str) -> Result<Value> {
    let stores = Stores::open(data, &[("stockctl", false)])?;
    let record = find(&stores, &key.to_uppercase(), false)?
        .ok_or_else(|| Error::refusal("ITEM_NOT_FOUND", ""))?;
    Ok(item_json(&record))
}
/// List stock records in primary-key order.
pub fn items(data: &Path) -> Result<Value> {
    let stores = Stores::open(data, &[("stockctl", false)])?;
    Ok(json!({"items":all(&stores,"stock_key")?.iter().map(item_json).collect::<Vec<_>>()}))
}
/// Create or amend a stock item with supplier and analysis validation.
pub fn save(data: &Path, key: Option<&str>, body: &Value) -> Result<Value> {
    let allowed = [
        "stockNumber",
        "abbrev",
        "description",
        "location",
        "supplier1",
        "supplier2",
        "supplier3",
        "salesAnalysisCode",
        "purchaseAnalysisCode",
        "servicesOnly",
        "quantityHeld",
        "reorderPoint",
        "reorderQuantity",
        "onOrder",
        "backOrdered",
        "salesOrdersOutstanding",
        "retailPrice",
        "averageCost",
        "stockValue",
        "dateOrdered",
        "dateDue",
    ];
    fields(body, &allowed)?;
    if key.is_some() && (body.get("abbrev").is_some() || body.get("stockNumber").is_some()) {
        return Err(Error::validation());
    }
    let number_key = if let Some(key) = key {
        key.trim_end().to_uppercase()
    } else {
        input(body, "stockNumber", "", 13)?.to_uppercase()
    };
    let stores = open_write(data, true, false)?;
    let sys = system(&stores)?;
    let result = (|| {
        if number_key.is_empty() {
            return Err(Error::refusal("NO_ITEM", ""));
        }
        let current = find(&stores, &number_key, false)?;
        let mut record = if key.is_some() {
            current.ok_or_else(|| {
                // The action adapter represents a null path parameter as "None".
                if key == Some("None") {
                    Error::refusal("NO_ITEM", "")
                } else {
                    Error::refusal("ST114", "ST114 Stock Number not found")
                }
            })?
        } else {
            let abbrev = input(body, "abbrev", "", 7)?.to_uppercase();
            if abbrev.is_empty() {
                return Err(Error::refusal(
                    "ST102",
                    "ST102 Abbreviated Stock number Must be present",
                ));
            }
            if current.is_some() {
                return Err(Error::refusal(
                    "ST113",
                    "ST113 Abbreviated Stock Number is already on file",
                ));
            }
            if find(&stores, &abbrev, true)?.is_some() {
                return Err(Error::refusal(
                    "ST116",
                    "ST116 Stock Number is already on file",
                ));
            }
            let mut record = invoices::blank(&stores.connection, "stockctl")?;
            put(&mut record, "stock_key", number_key.clone());
            put(&mut record, "stock_abrev_key", abbrev);
            put(&mut record, "stock_services_flag", "N");
            put(&mut record, "stock_last_actual_cost", "0.00");
            for (_, column, places) in MONEY {
                put(&mut record, column, fixed(Decimal::ZERO, places));
            }
            record
        };
        for (field, column, width) in [
            ("description", "stock_desc", 32),
            ("location", "stock_location", 10),
            ("supplier1", "stock_supplier_p1", 7),
            ("supplier2", "stock_supplier_p2", 7),
            ("supplier3", "stock_supplier_p3", 7),
        ] {
            let mut value = input(body, field, text(&record, column), width)?;
            if field.starts_with("supplier") {
                value = supplier_key(&value.to_uppercase())?;
                if !value.is_empty()
                    && store::rows(
                        &stores.connection,
                        "SELECT purch_key FROM purchled WHERE purch_key=?",
                        &[&value],
                    )?
                    .is_empty()
                {
                    return Err(Error::refusal("ST101", "ST101 Supplier not found"));
                }
            }
            put(&mut record, column, value);
        }
        for (field, column) in COUNTS {
            let value = integer(body, field, number(&record, column), false)?;
            put(&mut record, column, value);
        }
        for (field, prefix, ledger) in [
            ("purchaseAnalysisCode", "pa", "P"),
            ("salesAnalysisCode", "sa", "S"),
        ] {
            let default = format!(
                "{}{}",
                text(&record, &format!("stock_{prefix}_first")),
                text(&record, &format!("stock_{prefix}_second"))
            );
            let value = input(body, field, &default, 2)?.to_lowercase();
            if !value.is_empty() {
                let first = &value[..1];
                let second = value.get(1..).unwrap_or("");
                if store::rows(
                    &stores.connection,
                    "SELECT * FROM analysis WHERE pa_system=? AND pa_first=? AND pa_second=?",
                    &[&ledger, &first, &second],
                )?
                .is_empty()
                {
                    return Err(Error::refusal(
                        if ledger == "P" { "ST111" } else { "ST110" },
                        if ledger == "P" {
                            "ST111 Cannot find Purchase Ledger Analysis Code"
                        } else {
                            "ST110 Cannot find Sales Ledger Analysis Code"
                        },
                    ));
                }
                put(&mut record, &format!("stock_{prefix}_system"), ledger);
            }
            put(
                &mut record,
                &format!("stock_{prefix}_first"),
                value.get(..1).unwrap_or(""),
            );
            put(
                &mut record,
                &format!("stock_{prefix}_second"),
                value.get(1..).unwrap_or(""),
            );
        }
        for (field, column, places) in MONEY {
            let value = money_input(
                body,
                field,
                amount(&record, column),
                if field == "stockValue" { 9 } else { 7 },
                places,
            )?;
            put(&mut record, column, fixed(value, places));
        }
        if amount(&record, "stock_value") == Decimal::ZERO && number(&record, "stock_held") != 0 {
            let value =
                amount(&record, "stock_cost") * Decimal::from(number(&record, "stock_held"));
            put(&mut record, "stock_value", fixed(packed(value, 9, 2), 2));
        }
        for (field, column) in [
            ("dateOrdered", "stock_order_date"),
            ("dateDue", "stock_order_due"),
        ] {
            let current = number(&record, column);
            let entered = date_input(body, field, current)?;
            let day = if key.is_some() && entered == 0 {
                current
            } else {
                entered
            };
            put(&mut record, column, day);
        }
        let services = boolean(
            body,
            "servicesOnly",
            text(&record, "stock_services_flag") == "Y",
        )?;
        put(
            &mut record,
            "stock_services_flag",
            if services { "Y" } else { "N" },
        );
        if services {
            for column in [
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
                put(&mut record, column, 0);
            }
            put(&mut record, "stock_construct_item", "");
            put(&mut record, "stock_value", "0.00");
        }
        store::insert(&stores.connection, "stockctl", &record)?;
        Ok(item_json(&record))
    })();
    complete(stores, &sys, result)
}
/// Delete an unused stock item, or renumber one without outstanding orders.
pub fn maintain(data: &Path, key: &str, body: Option<&Value>) -> Result<Value> {
    if let Some(body) = body {
        fields(body, &["newStockNumber", "newAbbrev"])?;
    }
    let stores = open_write(data, false, false)?;
    let sys = system(&stores)?;
    let result = (|| {
        let null_path = key == "None";
        let key = key.trim_end().to_uppercase();
        if key.is_empty() {
            return Err(Error::refusal("NO_ITEM", ""));
        }
        let mut record = find(&stores, &key, false)?.ok_or_else(|| {
            // The action adapter represents a null path parameter as "None".
            if null_path {
                Error::refusal("NO_ITEM", "")
            } else {
                Error::refusal("ST114", "ST114 Stock Number not found")
            }
        })?;
        let orders =
            number(&record, "stock_on_order") != 0 || number(&record, "stock_back_ordered") != 0;
        if body.is_none() && (orders || number(&record, "stock_held") != 0) {
            return Err(Error::refusal(
                "ST107",
                "ST107 Cannot Delete record as non zero values exist",
            ));
        }
        if body.is_some() && orders {
            return Err(Error::refusal(
                "ST109",
                "ST109 Cannot Renumber record as Order values exist",
            ));
        }
        let result = if let Some(body) = body {
            let new_key = input(body, "newStockNumber", "", 13)?.to_uppercase();
            let abbrev = input(body, "newAbbrev", "", 7)?.to_uppercase();
            if new_key.is_empty() {
                return Err(Error::refusal("NO_ITEM", ""));
            }
            if abbrev.is_empty() {
                return Err(Error::refusal(
                    "ST102",
                    "ST102 Abbreviated Stock number Must be present",
                ));
            }
            if find(&stores, &new_key, false)?.is_some() || find(&stores, &abbrev, true)?.is_some()
            {
                return Err(Error::refusal(
                    "ST117",
                    "ST117 Stock Number/Abrev No. is already on file",
                ));
            }
            put(&mut record, "stock_key", new_key);
            put(&mut record, "stock_abrev_key", abbrev);
            store::insert(&stores.connection, "stockctl", &record)?;
            stores
                .connection
                .execute("DELETE FROM stockctl WHERE stock_key=?", [&key])?;
            item_json(&record)
        } else {
            stores
                .connection
                .execute("DELETE FROM stockctl WHERE stock_key=?", [&key])?;
            Value::Null
        };
        Ok(result)
    })();
    complete(stores, &sys, result)
}
fn lookup(stores: &Stores, reference: &str) -> Result<Record> {
    if reference.is_empty() {
        return Err(Error::refusal("NO_ITEM", ""));
    }
    find(stores, reference, reference.len() <= 7)?.ok_or_else(|| {
        if reference.len() <= 7 {
            Error::refusal("ST203", "ST203 Abbreviated Stock number not present")
        } else {
            Error::refusal("ST214", "ST214 Stock Number not found")
        }
    })
}
/// Replace purchase-order information without creating an audit transaction.
pub fn order(data: &Path, body: &Value) -> Result<Value> {
    fields(
        body,
        &["item", "onOrder", "backOrdered", "dateOrdered", "dateDue"],
    )?;
    let reference = input(body, "item", "", 13)?.to_uppercase();
    let stores = open_write(data, false, true)?;
    let sys = system(&stores)?;
    publish(data, "")?;
    let result = (|| {
        let mut record = lookup(&stores, &reference)?;
        if text(&record, "stock_services_flag") == "Y" {
            return Err(Error::refusal("ST217", "ST217 Services only Product"));
        }
        for (field, column) in [
            ("onOrder", "stock_on_order"),
            ("backOrdered", "stock_back_ordered"),
        ] {
            let value = integer(body, field, number(&record, column), false)?;
            if value == 999999 {
                return Err(Error::refusal(
                    "ST204",
                    "ST204 Quantity cannot equal or exceed 999,999",
                ));
            }
            put(&mut record, column, value);
        }
        for (field, column) in [
            ("dateOrdered", "stock_order_date"),
            ("dateDue", "stock_order_due"),
        ] {
            let day = date_input(body, field, number(&record, column))?;
            put(&mut record, column, day);
        }
        let print = movement_print(&sys, &record, None, "order", Decimal::ZERO, Decimal::ZERO);
        store::insert(&stores.connection, "stockctl", &record)?;
        let result = item_json(&record);
        publish(data, &print)?;
        Ok(result)
    })();
    complete(stores, &sys, result)
}
/// Add or deduct stock, preserving truncation, rounding and unsigned counters.
pub fn movement(data: &Path, body: &Value, addition: bool) -> Result<Value> {
    fields(
        body,
        if addition {
            &["item", "quantity", "unitCost"]
        } else {
            &["item", "quantity"]
        },
    )?;
    let reference = input(body, "item", "", 13)?.to_uppercase();
    let qty = integer(body, "quantity", 0, true)?;
    let cost = if addition {
        money_input(body, "unitCost", Decimal::ZERO, 6, 2)?
    } else {
        Decimal::ZERO
    };
    let stores = open_write(data, false, true)?;
    publish(data, "")?;
    let mut sys = system(&stores)?;
    let mut record = match lookup(&stores, &reference) {
        Ok(record) => record,
        Err(error) => return refused(stores, &error.code, &error.message),
    };
    if addition && text(&record, "stock_services_flag") == "Y" {
        return refused(stores, "ST217", "ST217 Services only Product");
    }
    if qty == 0 {
        return refused(stores, "ZERO_QUANTITY", "");
    }
    if qty.abs() == 999999 {
        return refused(
            stores,
            "ST204",
            "ST204 Quantity cannot equal or exceed 999,999",
        );
    }
    let held = number(&record, "stock_held");
    let new_qty = held + if addition { qty } else { -qty };
    if (addition && held + qty.abs() > 999999) || new_qty > 999999 {
        return refused(
            stores,
            "ST205",
            "ST205 Quantity in Stock cannot exceed 999,999",
        );
    }
    if new_qty < 0 {
        return refused(
            stores,
            "ST206",
            "ST206 Quantity in Stock cannot be less than zero",
        );
    }
    if text(&record, "stock_services_flag") == "Y" {
        return refused(stores, "ST217", "ST217 Services only Product");
    }
    if addition && cost == Decimal::ZERO {
        return refused(stores, "UNIT_COST_REQUIRED", "");
    }
    let unit = if addition {
        cost
    } else {
        amount(&record, "stock_cost")
    };
    let change = Decimal::from(qty) * unit * Decimal::from(if addition { 1 } else { -1 });
    let change = packed(change, if addition { 8 } else { 9 }, 2);
    let old = packed(
        Decimal::from(held + number(&record, "stock_work_in_progress"))
            * amount(&record, "stock_cost"),
        8,
        2,
    );
    let original = record.clone();
    if addition {
        let value = if (old + change).abs() >= Decimal::from(100000000) {
            dec("99999999.99")
        } else {
            old + change
        };
        let average = if new_qty == 0 {
            Decimal::ZERO
        } else {
            (value / Decimal::from(new_qty))
                .round_dp_with_strategy(4, RoundingStrategy::MidpointAwayFromZero)
        };
        put(
            &mut record,
            "stock_cost",
            fixed(packed(average, 6, 4).abs(), 4),
        );
        put(&mut record, "stock_value", fixed(value.abs(), 2));
        put(&mut record, "stock_last_actual_cost", fixed(cost, 2));
        let back = (number(&record, "stock_back_ordered") + number(&record, "stock_on_order")
            - qty.abs())
        .max(0);
        put(&mut record, "stock_on_order", 0);
        put(&mut record, "stock_back_ordered", back);
        if back == 0 {
            put(&mut record, "stock_order_date", 0);
            put(&mut record, "stock_order_due", 0);
        }
    } else {
        let value = Decimal::from(new_qty + number(&record, "stock_work_in_progress")) * unit;
        put(&mut record, "stock_value", fixed(value, 2));
    }
    put(&mut record, "stock_held", new_qty);
    let month = from_days(number(&sys, "run_date")).month();
    for column in [
        if addition {
            "stock_adds"
        } else {
            "stock_deducts"
        }
        .to_string(),
        format!(
            "stock_td_{}__{month:02}",
            if addition { "adds" } else { "deds" }
        ),
    ] {
        let value = (number(&record, &column) + qty).abs();
        put(&mut record, &column, value);
    }
    let ordinal = stores.connection.query_row(
        "SELECT coalesce(max(ordinal),0)+1 FROM staudit",
        [],
        |row| row.get::<_, i64>(0),
    )?;
    let entry = json!({"ordinal":ordinal,"audit_type":if addition{1}else{2},"audit_invoice_po":0,"audit_cr_for_invoice":0,"audit_stock_key":text(&record,"stock_key"),"audit_desc":text(&record,"stock_desc"),"audit_process_date":uk(number(&sys,"run_date")),"audit_reverse_transaction":i64::from(qty<0),"audit_transaction_qty":qty,"audit_unit_cost":fixed(unit,4),"audit_stock_value_change":fixed(change,2),"audit_no":number(&sys,"stk_audit_no")});
    store::insert(&stores.connection, "staudit", entry.as_object().unwrap())?;
    put(&mut sys, "stk_activity_rep_run", 0);
    store::insert(&stores.connection, "stockctl", &record)?;
    let print = movement_print(
        &sys,
        &original,
        Some(qty),
        if addition { "add" } else { "deduct" },
        unit,
        change,
    );
    let result = json!({"stockNumber":text(&record,"stock_key"),"quantity":qty,"unitCost":fixed(unit,4),"valueChange":fixed(change,2),"item":item_json(&record)});
    finish(stores, &sys)?;
    publish(data, &print)?;
    Ok(result)
}
fn audit_entries(stores: &Stores) -> Result<Vec<Record>> {
    store::rows(
        &stores.connection,
        "SELECT * FROM staudit ORDER BY ordinal",
        &[],
    )
}
fn audit_json(entry: &Record) -> Value {
    let raw = text(entry, "audit_process_date");
    let day = NaiveDate::parse_from_str(raw, "%d/%m/%Y")
        .map(|day| json!(day.to_string()))
        .unwrap_or(Value::Null);
    json!({"type":match number(entry,"audit_type"){1=>"addition",2=>"deduction",3=>"3",4=>"4",5=>"5",_=>"0"},"stockNumber":text(entry,"audit_stock_key"),"description":text(entry,"audit_desc"),"date":day,"quantity":number(entry,"audit_transaction_qty"),"unitCost":text(entry,"audit_unit_cost"),"valueChange":text(entry,"audit_stock_value_change"),"reversal":number(entry,"audit_reverse_transaction")==1})
}
/// Read the sequential audit trail without changing stores.
pub fn audit(data: &Path) -> Result<Value> {
    let stores = Stores::open(data, &[("system", false), ("staudit", false)])?;
    let sys = system(&stores)?;
    Ok(
        json!({"batch":number(&sys,"stk_audit_no"),"entries":audit_entries(&stores)?.iter().map(audit_json).collect::<Vec<_>>()}),
    )
}
/// Print audit totals and optionally clear the trail, advancing its batch number.
pub fn period_end(data: &Path, body: &Value) -> Result<Value> {
    fields(body, &["clearAudit"])?;
    let clear = boolean(body, "clearAudit", false)?;
    let stores = open_write(data, false, true)?;
    let mut sys = system(&stores)?;
    let batch = number(&sys, "stk_audit_no");
    let entries = audit_entries(&stores)?;
    let mut adds = Vec::new();
    let mut deds = Vec::new();
    let mut total_add = Decimal::ZERO;
    let mut total_ded = Decimal::ZERO;
    for entry in &entries {
        let addition = [1, 4].contains(&number(entry, "audit_type"));
        let item = audit_json(entry);
        let mut value = json!({"date":item["date"],"stockNumber":item["stockNumber"],"description":item["description"],"quantity":item["quantity"],"valueChange":item["valueChange"]});
        if addition {
            value["unitCost"] = json!(fixed(amount(entry, "audit_unit_cost"), 2));
            total_add += amount(entry, "audit_stock_value_change");
            adds.push(value);
        } else {
            total_ded += amount(entry, "audit_stock_value_change");
            deds.push(value);
        }
    }
    let print = audit_print(&sys, &entries, total_add, total_ded);
    put(&mut sys, "stk_activity_rep_run", 1);
    if clear {
        stores.connection.execute("DELETE FROM staudit", [])?;
        put(
            &mut sys,
            "stk_audit_no",
            if batch >= 99999 { 1 } else { batch + 1 },
        );
    }
    let result = json!({"batch":batch,"additions":adds,"deductions":deds,"totalAdditions":fixed(total_add,2),"totalDeductions":fixed(total_ded,2),"netChange":fixed(total_add+total_ded,2),"auditCleared":clear});
    publish(data, &print)?;
    finish(stores, &sys)?;
    Ok(result)
}
/// Clear current-period and/or year counters only after the audit reports.
pub fn cycle(data: &Path, body: &Value) -> Result<Value> {
    fields(body, &["clearPeriod", "clearYear"])?;
    let period = boolean(body, "clearPeriod", false)?;
    let year = boolean(body, "clearYear", false)?;
    let stores = open_write(data, false, false)?;
    let sys = system(&stores)?;
    if (period || year) && number(&sys, "stk_activity_rep_run") == 0 {
        return Err(Error::refusal(
            "S-045",
            "You have NOT run audit reports / S-045 Press Return For Menu",
        ));
    }
    if period || year {
        for mut record in all(&stores, "stock_key")? {
            if period {
                for field in [
                    "stock_adds",
                    "stock_deducts",
                    "stock_wip_adds",
                    "stock_wip_deds",
                ] {
                    put(&mut record, field, 0);
                }
            }
            if year {
                for month in 1..=12 {
                    for field in ["adds", "deds", "wip_adds", "wip_deds"] {
                        put(&mut record, &format!("stock_td_{field}__{month:02}"), 0);
                    }
                }
            }
            store::insert(&stores.connection, "stockctl", &record)?;
        }
    }
    finish(stores, &sys)?;
    Ok(json!({"clearedPeriod":period,"clearedYear":year}))
}
fn cell(line: &mut [u8], offset: usize, width: usize, raw: &str) {
    for (index, byte) in raw.bytes().take(width).enumerate() {
        if offset + index < line.len() {
            line[offset + index] = byte;
        }
    }
}
fn row(cells: &[(usize, usize, String)]) -> String {
    let mut line = vec![b' '; 132];
    for (offset, width, raw) in cells {
        cell(&mut line, *offset, *width, raw);
    }
    String::from_utf8(line).unwrap()
}
fn line(out: &mut String, raw: &str, advance: usize) {
    out.push_str(&"\n".repeat(advance));
    out.push_str(&format!("{raw:132}"));
}
fn edited(value: Decimal, width: usize, places: u32, sign: bool, comma: bool) -> String {
    let mut raw = fixed(value.abs(), places);
    if comma {
        let point = raw.find('.').unwrap_or(raw.len());
        if point > 3 {
            raw.insert(point - 3, ',');
        }
    }
    if sign {
        raw.push(if value < Decimal::ZERO { '-' } else { ' ' });
    }
    format!("{raw:>width$}")
}
fn count(value: i64, width: usize, sign: bool) -> String {
    edited(Decimal::from(value), width, 0, sign, false)
}
fn grouped_money(value: Decimal) -> String {
    // Audit totals use ZZZ,ZZZ,ZZ9.99, unlike the single-comma detail fields.
    // Valuation values and totals use the same two-comma picture.
    let mut raw = fixed(value.abs(), 2);
    let mut position = raw.find('.').unwrap_or(raw.len());
    while position > 3 {
        position -= 3;
        raw.insert(position, ',');
    }
    format!("{raw:>14}")
}
fn header(sys: &Record, title: &str, subtitle: &str, movement: bool, page: usize) -> String {
    let mut out = row(&[
        (
            0,
            16,
            if movement {
                "ST020 (3.01.29)"
            } else {
                "ST030 (3.01.22)"
            }
            .into(),
        ),
        (55, 42, title.into()),
        (124, 5, "Page ".into()),
        (129, 3, format!("{page:>3}")),
    ]);
    let mut cells = vec![
        (0, if movement { 61 } else { 40 }, text(sys, "usera").into()),
        (116, 10, uk(number(sys, "run_date"))),
        (127, 5, Utc::now().format("%H:%M").to_string()),
    ];
    if !subtitle.is_empty() {
        cells.push((
            if movement {
                61
            } else {
                (133 - subtitle.len()) / 2 - 1
            },
            subtitle.len(),
            subtitle.into(),
        ));
    }
    out.push('\n');
    out.push_str(&row(&cells));
    out.push('\n');
    out
}
fn movement_print(
    sys: &Record,
    record: &Record,
    qty: Option<i64>,
    kind: &str,
    unit: Decimal,
    change: Decimal,
) -> String {
    let title = match kind {
        "add" => "Stock Addition Report",
        "deduct" => "Stock Deduction Report",
        _ => "Stock Orders Update",
    };
    let mut out = header(sys, title, "", true, 1);
    line(&mut out, &row(&[(78, 9, "Change in".into())]), 1);
    let mut heads = vec![
        (
            0,
            11,
            if kind == "order" { "" } else { "Proc. Date" }.into(),
        ),
        (
            11,
            57,
            "Stock Number  Description                         Qty    ".into(),
        ),
    ];
    heads.push((
        68,
        5,
        if kind == "order" {
            "B'Qty"
        } else if kind == "add" {
            "Price"
        } else {
            ""
        }
        .into(),
    ));
    heads.push((
        73,
        19,
        if kind == "order" {
            ""
        } else {
            "    Stock Value    "
        }
        .into(),
    ));
    if kind != "deduct" {
        heads.push((
            92,
            39,
            if kind == "order" {
                "Order Date    Date Due"
            } else {
                "Order Date    Date Due     Order Status"
            }
            .into(),
        ));
    }
    line(&mut out, &row(&heads), 1);
    line(&mut out, "", 1);
    let mut cells = vec![
        (
            0,
            11,
            if kind == "order" {
                String::new()
            } else {
                uk(number(sys, "run_date"))
            },
        ),
        (11, 14, text(record, "stock_key").into()),
        (25, 32, text(record, "stock_desc").into()),
        (
            57,
            8,
            count(qty.unwrap_or(number(record, "stock_on_order")), 8, true),
        ),
    ];
    if kind == "add" {
        cells.push((65, 11, edited(unit, 11, 2, true, false)));
    }
    if kind == "order" {
        cells.push((67, 6, count(number(record, "stock_back_ordered"), 6, false)));
    }
    if kind != "order" {
        cells.push((76, 13, edited(change, 13, 2, true, true)));
    }
    if kind != "deduct" {
        cells.push((92, 13, uk(number(record, "stock_order_date"))));
        cells.push((105, 13, uk(number(record, "stock_order_due"))));
        let due = number(record, "stock_order_due");
        let days = number(sys, "run_date") - due;
        if kind == "add" && due != 0 && days != 0 {
            cells.push((118, 3, count(days.abs() % 1000, 3, false)));
            cells.push((
                121,
                10,
                if days > 0 {
                    " Days Late"
                } else {
                    " Days Early"
                }
                .into(),
            ));
        }
    }
    line(&mut out, &row(&cells), 1);
    out.push('\n');
    out
}
fn audit_print(sys: &Record, entries: &[Record], adds: Decimal, deds: Decimal) -> String {
    let mut out = header(
        sys,
        "Deductions Stock Audit Report",
        &format!("Batch {:>3}", number(sys, "stk_audit_no")),
        true,
        1,
    );
    line(
        &mut out,
        "Proc. Date Stock Number  Description                         Qty    Price    Stock Value    Source/Inv.no.",
        1,
    );
    line(&mut out, "", 1);
    for entry in entries
        .iter()
        .filter(|entry| [2, 3, 5].contains(&number(entry, "audit_type")))
    {
        let mut source = String::new();
        if number(entry, "audit_type") == 3 {
            source = format!("Invoicing/{:08}", number(entry, "audit_invoice_po"));
        }
        if number(entry, "audit_type") == 5 {
            source = format!(
                "Credit note/{:08} for {:08}",
                number(entry, "audit_invoice_po"),
                number(entry, "audit_cr_for_invoice")
            );
        }
        line(
            &mut out,
            &row(&[
                (0, 11, text(entry, "audit_process_date").into()),
                (11, 14, text(entry, "audit_stock_key").into()),
                (25, 32, text(entry, "audit_desc").into()),
                (
                    57,
                    8,
                    count(number(entry, "audit_transaction_qty"), 8, true),
                ),
                (
                    76,
                    13,
                    edited(amount(entry, "audit_stock_value_change"), 13, 2, true, true),
                ),
                (92, 39, source),
            ]),
            1,
        );
    }
    for (label, value, advance) in [
        (" Total Additions   ", adds, 3),
        (" Total Deductions  ", deds, 1),
    ] {
        line(
            &mut out,
            &row(&[(55, 19, label.into()), (74, 14, grouped_money(value))]),
            advance,
        );
    }
    line(&mut out, &row(&[(74, 15, "-------------- ".into())]), 1);
    line(
        &mut out,
        &row(&[
            (55, 19, " Total Changes     ".into()),
            (74, 14, grouped_money(adds + deds)),
        ]),
        1,
    );
    line(&mut out, &row(&[(74, 15, "============== ".into())]), 1);
    out.push('\n');
    out
}
fn publish(data: &Path, print: &str) -> Result<()> {
    std::fs::write(data.join("prt-1"), print)?;
    Ok(())
}
/// Print valuation, activity or reorder reports with the legacy range and selection rules.
pub fn report(data: &Path, kind: &str, body: &Value) -> Result<Value> {
    fields(
        body,
        &[
            "selection",
            "fromStockNumber",
            "toStockNumber",
            "fromAbbrev",
            "toAbbrev",
        ],
    )?;
    if !["valuation", "reorder", "activity"].contains(&kind) {
        return Err(Error::validation());
    }
    let selection = if kind == "valuation" {
        "all".to_owned()
    } else {
        input(body, "selection", "all", 20)?
    };
    if kind == "reorder"
        && !["all", "understocked", "out-of-stock", "on-order"].contains(&selection.as_str())
        || kind == "activity" && !["all", "current-period", "to-date"].contains(&selection.as_str())
    {
        return Err(Error::validation());
    }
    let low = input(body, "fromStockNumber", "", 13)?.to_uppercase();
    let high = input(body, "toStockNumber", "", 13)?.to_uppercase();
    let ablow = input(body, "fromAbbrev", "", 7)?.to_uppercase();
    let abhigh = input(body, "toAbbrev", "", 7)?.to_uppercase();
    let ranged = ![&low, &high, &ablow, &abhigh]
        .iter()
        .all(|raw| raw.is_empty());
    let stores = Stores::open(
        data,
        &[
            ("system", true),
            ("stockctl", false),
            ("analysis", true),
            ("value", true),
        ],
    )?;
    invoices::defaults(&stores.connection)?;
    let sys = system(&stores)?;
    let result = (|| {
        if (!low.is_empty() || !high.is_empty()) && (!ablow.is_empty() || !abhigh.is_empty()) {
            return Err(Error::refusal(
                "ST304",
                "ST304 You cannot specify both Stock AND Abrev numbers / S-015 Press Return To Continue",
            ));
        }
        if !low.is_empty() && !high.is_empty() && low > high {
            return Err(Error::refusal(
                "ST307",
                "ST307 Stock From MUST be less than Stock To / S-015 Press Return To Continue",
            ));
        }
        if !ablow.is_empty() && !abhigh.is_empty() && ablow > abhigh {
            return Err(Error::refusal(
                "ST308",
                "ST308 Abrev From MUST be less than Abrev To / S-015 Press Return To Continue",
            ));
        }
        // Without a lower bound there is no START; READ NEXT uses the primary key.
        let by_key = ablow.is_empty() && (!low.is_empty() || ranged);
        let records = all(
            &stores,
            if by_key {
                "stock_key"
            } else {
                "stock_abrev_key"
            },
        )?;
        let mut selected = Vec::new();
        let upper = if abhigh.is_empty() {
            String::new()
        } else {
            format!("{abhigh:z<7}")
        };
        let lower = if !ablow.is_empty() && ablow.len() < 7 {
            format!("{ablow:<6}0")
        } else {
            ablow.clone()
        };
        if !low.is_empty()
            && !records
                .iter()
                .any(|record| text(record, "stock_key") >= low.as_str())
        {
            publish(data, "")?;
            return Err(Error::refusal(
                "ST306",
                "ST306 Stock Number not found / S-015 Press Return To Continue",
            ));
        }
        if !lower.is_empty()
            && !records
                .iter()
                .any(|record| text(record, "stock_abrev_key") >= lower.as_str())
        {
            publish(data, "")?;
            return Err(Error::refusal(
                "ST305",
                "ST305 Abbreviated Stock number not present / S-015 Press Return To Continue",
            ));
        }
        for record in records {
            if (!low.is_empty() && text(&record, "stock_key") < low.as_str())
                || (!lower.is_empty() && text(&record, "stock_abrev_key") < lower.as_str())
            {
                continue;
            }
            let adds = (1..=12)
                .map(|month| number(&record, &format!("stock_td_adds__{month:02}")))
                .sum::<i64>();
            let deds = (1..=12)
                .map(|month| number(&record, &format!("stock_td_deds__{month:02}")))
                .sum::<i64>();
            if kind == "activity"
                && selection == "current-period"
                && number(&record, "stock_adds") == 0
                && number(&record, "stock_deducts") == 0
            {
                continue;
            }
            if kind == "activity" && selection == "to-date" && adds == 0 && deds == 0 {
                continue;
            }
            if kind == "reorder" && (selection != "all" || ranged) {
                if text(&record, "stock_services_flag") == "Y" {
                    continue;
                }
                if selection == "understocked"
                    && number(&record, "stock_reorder_pnt") < number(&record, "stock_held")
                {
                    continue;
                }
                if selection == "out-of-stock" && number(&record, "stock_held") != 0 {
                    continue;
                }
                if selection == "on-order"
                    && [
                        "stock_on_order",
                        "stock_back_ordered",
                        "stock_order_date",
                        "stock_order_due",
                    ]
                    .iter()
                    .all(|field| number(&record, field) == 0)
                {
                    continue;
                }
            }
            if (!high.is_empty() && text(&record, "stock_key") > high.as_str())
                || (!upper.is_empty() && text(&record, "stock_abrev_key") > upper.as_str())
            {
                break;
            }
            selected.push(record);
        }
        if selected.is_empty() && ranged {
            publish(data, "")?;
            return Err(Error::refusal(
                if !low.is_empty() || !high.is_empty() {
                    "ST302"
                } else {
                    "ST303"
                },
                if !low.is_empty() || !high.is_empty() {
                    "ST302 There were no Stock numbers within the specified range"
                } else {
                    "ST303 There were no Abrev Stock numbers within the specified range"
                },
            ));
        }
        let subtitle = report_subtitle(kind, &selection, &low, &high, &ablow, &upper, ranged);
        let title = match kind {
            "valuation" => "Stock Valuation Report",
            "activity" => "Stock Activity Report",
            _ => "Stock Re-Order Report",
        };
        let mut print = header(&sys, title, &subtitle, false, 1);
        let mut results = Vec::new();
        let mut total = Decimal::ZERO;
        let heads = match kind {
            "valuation" => (
                "<------- Stock ------>                                      Average       Replace     Stock             Value in    Retail",
                "Abrev    Number         Description                           Cost          Cost        Qty             Stockroom    Price ",
            ),
            "activity" => (
                "<------ Stock ------>                                  Current  Retail   Average      Stock   <- Current Month -><- Year to Date -->",
                "Abrev     Number      Description                       Stock   Price      Cost       Value      Add   Ded    Net   Add   Ded    Net",
            ),
            _ => (
                "<------ Stock ------>                                     Supp    Stock < ReOrder >  Unit     On   <------- Date ------>    Bk   WIP",
                "Abrev     Number     Flg Description                      Number   Qty    Pnt   Qty  Cost    Order  Ordered      Due       Ord   Qty",
            ),
        };
        line(&mut print, heads.0, 1);
        line(&mut print, heads.1, 1);
        line(&mut print, "", 1);
        for record in &selected {
            let (value, raw) = report_row(record, kind, selection == "all" && !ranged);
            results.push(value);
            line(&mut print, &raw, 1);
            total += amount(record, "stock_value");
        }
        if kind == "valuation" {
            line(&mut print, &row(&[(99, 14, "--------------".into())]), 2);
            line(
                &mut print,
                &row(&[
                    (86, 13, "Total Value: ".into()),
                    (99, 14, grouped_money(total)),
                ]),
                1,
            );
            line(&mut print, &row(&[(99, 14, "==============".into())]), 1);
        }
        if !selected.is_empty() || kind == "valuation" {
            print.push('\n');
            publish(data, &print)?;
        } else {
            publish(data, "")?;
        }
        Ok(if kind == "valuation" {
            json!({"items":results,"totalValue":fixed(total,2)})
        } else {
            json!({"items":results})
        })
    })();
    complete(stores, &sys, result)
}
fn report_subtitle(
    kind: &str,
    selection: &str,
    low: &str,
    high: &str,
    ablow: &str,
    abhigh: &str,
    ranged: bool,
) -> String {
    let prefix = match (kind, selection) {
        ("valuation", _) => "",
        ("activity", "current-period") => "Active in Current Month ",
        ("activity", "to-date") => "Active in Year To Date To Date ",
        (_, "understocked") => "Understocked ",
        (_, "out-of-stock") => "Not in Stock ",
        (_, "on-order") => "On Order ",
        _ => "All ",
    };
    if !ranged {
        return format!("{}Items", if kind == "valuation" { "All " } else { prefix });
    }
    let range = if !low.is_empty() || !high.is_empty() {
        format!(
            "{} through {}",
            if low.is_empty() {
                "Start".into()
            } else {
                format!("{low:13}")
            },
            if high.is_empty() {
                "End".into()
            } else {
                format!("{high:13}")
            }
        )
    } else {
        format!(
            "{} through {}",
            if ablow.is_empty() { "Start" } else { ablow },
            if abhigh.is_empty() { "End" } else { abhigh }
        )
    };
    format!("{prefix}Items ranging from {range}")
}
fn report_row(record: &Record, kind: &str, all_activity: bool) -> (Value, String) {
    let item = item_json(record);
    let held = number(record, "stock_held");
    let cost = amount(record, "stock_cost");
    let retail = amount(record, "stock_retail");
    let value = amount(record, "stock_value");
    let mut cells = vec![
        (
            0,
            if kind == "valuation" { 9 } else { 8 },
            text(record, "stock_abrev_key").into(),
        ),
        (
            if kind == "valuation" { 9 } else { 8 },
            if kind == "valuation" { 15 } else { 14 },
            text(record, "stock_key").into(),
        ),
    ];
    let result = if kind == "valuation" {
        let mut average = edited(cost, 14, 4, false, true);
        if average.ends_with("00") {
            average.replace_range(12..14, "  ");
        }
        cells.extend([
            (24, 33, text(record, "stock_desc").into()),
            (57, 14, average),
            (
                71,
                12,
                edited(amount(record, "stock_last_actual_cost"), 12, 2, false, true),
            ),
            (83, 8, count(held, 8, false)),
            (99, 14, grouped_money(value)),
            (113, 12, edited(retail, 12, 2, false, true)),
        ]);
        json!({"abbrev":item["abbrev"],"stockNumber":item["stockNumber"],"description":item["description"],"averageCost":item["averageCost"],"lastCost":item["lastCost"],"quantityHeld":held,"stockValue":item["stockValue"],"retailPrice":item["retailPrice"]})
    } else if kind == "activity" {
        let adds = number(record, "stock_adds") % 1000000;
        let deds = number(record, "stock_deducts") % 1000000;
        let td_add = if all_activity {
            0
        } else {
            (1..=12)
                .map(|month| number(record, &format!("stock_td_adds__{month:02}")))
                .sum::<i64>()
        };
        let td_ded = if all_activity {
            0
        } else {
            (1..=12)
                .map(|month| number(record, &format!("stock_td_deds__{month:02}")))
                .sum::<i64>()
        };
        cells.extend([
            (22, 33, text(record, "stock_desc").into()),
            (55, 7, edited(Decimal::from(held), 7, 0, false, true)),
            (62, 10, edited(retail, 10, 2, false, true)),
            (72, 10, edited(cost, 10, 2, false, true)),
            (82, 12, edited(value, 12, 2, false, true)),
            (94, 6, count(adds, 6, false)),
            (100, 6, count(deds, 6, false)),
            (106, 7, count(adds - deds, 7, true)),
            (113, 6, count(td_add % 1000000, 6, false)),
            (119, 6, count(td_ded % 1000000, 6, false)),
            (125, 7, count(td_add - td_ded, 7, true)),
        ]);
        json!({"abbrev":item["abbrev"],"stockNumber":item["stockNumber"],"description":text(record,"stock_desc").chars().take(28).collect::<String>().trim_end(),"quantityHeld":held,"retailPrice":fixed(retail,2),"averageCost":fixed(cost,2),"stockValue":fixed(value,2),"periodAdditions":adds,"periodDeductions":deds,"periodNet":adds-deds,"toDateAdditions":td_add,"toDateDeductions":td_ded,"toDateNet":td_add-td_ded})
    } else {
        let under = held < number(record, "stock_reorder_pnt")
            && text(record, "stock_services_flag") != "Y";
        let flag = if text(record, "stock_services_flag") == "Y" {
            " "
        } else if under {
            "U"
        } else if held == 0 {
            "0"
        } else {
            " "
        };
        cells.extend([
            (22, 1, flag.into()),
            (25, 33, text(record, "stock_desc").into()),
            (58, 7, text(record, "stock_supplier_p1").into()),
            (65, 6, count(held, 6, false)),
            (71, 6, count(number(record, "stock_reorder_pnt"), 6, false)),
            (77, 6, count(number(record, "stock_std_reorder"), 6, false)),
            (83, 9, edited(cost, 9, 2, false, false)),
            (92, 6, count(number(record, "stock_on_order"), 6, false)),
            (99, 11, uk(number(record, "stock_order_date"))),
            (110, 10, uk(number(record, "stock_order_due"))),
            (
                120,
                6,
                count(number(record, "stock_back_ordered"), 6, false),
            ),
        ]);
        json!({"abbrev":item["abbrev"],"stockNumber":item["stockNumber"],"status":if flag=="U"{json!("understocked")}else if flag=="0"{json!("out-of-stock")}else{Value::Null},"description":item["description"],"supplier":item["supplier1"],"quantityHeld":held,"reorderPoint":item["reorderPoint"],"reorderQuantity":item["reorderQuantity"],"averageCost":fixed(cost,2),"onOrder":item["onOrder"],"dateOrdered":item["dateOrdered"],"dateDue":item["dateDue"],"backOrdered":item["backOrdered"]})
    };
    (result, row(&cells))
}
