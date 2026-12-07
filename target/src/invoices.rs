//! Invoice entry and the print/proof/post cycle (sl910–sl060).
use crate::{
    defaults, invoice_print,
    runtime::{self, AppState, Error, Record, Result, integer, text},
    stock::{date_number, display_day, iso_day, number, trunc},
};
use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::HeaderMap,
};
use rusqlite::{Connection, types::Value as SqlValue};
use rust_decimal::{Decimal, RoundingStrategy};
use serde_json::{Value, json};
use std::sync::Arc;

/// Format a monetary screen or elementary store item to two places.
pub fn money(value: Decimal) -> String {
    format!("{value:.2}")
}
fn rounded(value: Decimal) -> Decimal {
    value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
}
fn wrap(value: Decimal) -> Decimal {
    trunc(value, 2) % Decimal::from(10_000_000)
}
fn put(row: &mut Record, field: &str, value: Decimal) {
    row.insert(field.into(), json!(money(wrap(value))));
}
/// Combine the stored customer number and check digit.
pub fn customer_key(header: &Record) -> String {
    format!("{}{}", text(header, "ih_nos"), integer(header, "ih_check"))
}
/// The entry screen's invoice type labels.
pub fn kind(kind: i64) -> &'static str {
    match kind {
        1 => "receipt",
        3 => "credit note",
        4 => "pro-forma",
        _ => "account",
    }
}
fn report_kind(kind: i64) -> &'static str {
    match kind {
        1 => "Receipt",
        3 => "Cr. Note",
        _ => "Invoice",
    }
}
fn decimal_field(value: &Value, digits: usize, places: usize) -> Result<Decimal> {
    let raw = value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string());
    let parts: Vec<_> = raw.split('.').collect();
    if parts.len() > 2
        || parts[0].is_empty()
        || parts[0].len() > digits
        || !parts[0].bytes().all(|c| c.is_ascii_digit())
        || (parts.len() == 2
            && (parts[1].is_empty()
                || parts[1].len() > places
                || !parts[1].bytes().all(|c| c.is_ascii_digit())))
    {
        return Err(Error::validation("Invalid numeric invoice field"));
    }
    raw.parse()
        .map_err(|_| Error::validation("Invalid numeric invoice field"))
}
fn validate(input: &Record, amend: bool) -> Result<()> {
    for (field, value) in input {
        match field.as_str() {
            "customer" | "reference" | "order" | "date" => {
                let width = if field == "customer" { 7 } else { 10 };
                if !value.as_str().is_some_and(|s| runtime::ascii(s, width)) {
                    return Err(Error::validation("Invalid invoice text"));
                }
                if field == "date" {
                    let raw = text(input, "date");
                    if raw.len() != 10
                        || raw.as_bytes()[4] != b'-'
                        || raw.as_bytes()[7] != b'-'
                        || !raw
                            .bytes()
                            .enumerate()
                            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
                    {
                        return Err(Error::validation("Invalid date format"));
                    }
                }
            }
            "type" => {
                decimal_field(value, 1, 0)?;
            }
            "days" | "lateChargeDays" => {
                decimal_field(value, 2, 0)?;
            }
            "carriage" | "lateCharge" => {
                decimal_field(value, 7, 2)?;
            }
            "carriageVat" => {
                decimal_field(value, 6, 2)?;
            }
            "abortOnWarning" => {
                if !value.is_boolean() {
                    return Err(Error::validation("abortOnWarning must be boolean"));
                }
            }
            "lines" => {
                let lines = value
                    .as_array()
                    .ok_or_else(|| Error::validation("lines must be an array"))?;
                if lines.len() > 40 {
                    return Err(Error::validation("At most 40 invoice lines"));
                }
                for line in lines {
                    let row = line
                        .as_object()
                        .ok_or_else(|| Error::validation("Invalid invoice line"))?;
                    for (name, value) in row {
                        match name.as_str() {
                            "item" => {
                                if !value.as_str().is_some_and(|s| runtime::ascii(s, 13)) {
                                    return Err(Error::validation("Invalid item"));
                                }
                            }
                            "quantity" => {
                                decimal_field(value, 5, 0)?;
                            }
                            "discount" => {
                                decimal_field(value, 2, 2)?;
                            }
                            "vat" => {
                                decimal_field(value, 1, 0)?;
                            }
                            _ => return Err(Error::validation("Unknown invoice line field")),
                        }
                    }
                    if !amend && !row.contains_key("item") {
                        return Err(Error::validation("item is required"));
                    }
                }
            }
            _ => return Err(Error::validation(&format!("Unknown field {field}"))),
        }
    }
    if !amend && !input.contains_key("customer") {
        return Err(Error::validation("customer is required"));
    }
    Ok(())
}
fn get_int(row: &Record, field: &str, default: i64) -> i64 {
    row.get(field)
        .map(|v| {
            v.as_i64()
                .unwrap_or_else(|| v.as_str().unwrap_or("0").parse().unwrap_or(0))
        })
        .unwrap_or(default)
}
fn get_num(row: &Record, field: &str, default: Decimal) -> Decimal {
    if row.contains_key(field) {
        number(row, field)
    } else {
        default
    }
}
fn ready(system: &Record) -> Result<()> {
    if integer(system, "full_invoicing") == 0 {
        return Err(Error::refusal("NOT_AVAILABLE", ""));
    }
    Ok(())
}
fn entry_stores(state: &AppState, connection: &Connection, system: &Record) -> Result<()> {
    let first = integer(system, "file_status__15") == 0;
    runtime::attach(connection, &state.data, "analysis", first)?;
    if first {
        runtime::attach(connection, &state.data, "value", true)?;
    }
    for (name, write) in [
        ("invoice", true),
        ("salesled", false),
        ("delivery", false),
        ("openitm3", false),
    ] {
        runtime::attach(connection, &state.data, name, write)?;
    }
    if text(system, "sl_stock_link") == "Y" {
        runtime::attach(connection, &state.data, "stockctl", true).map_err(|_| {
            Error::refusal(
                "SL006",
                "Read Stock Error : 47  Input Denied / SL006 Note Details & Hit Return to continue",
            )
        })?;
        if integer(system, "stk_audit_used") == 1 {
            runtime::attach(connection,&state.data,"staudit",true).map_err(|error| {
            if state.data.join("staudit.db").exists(){Error::refusal("SL190","SL190 Error on Writing to Audit File 48 Output Denied / SL006 Note Details & Hit Return to continue")}else{error}
        })?;
        }
    }
    Ok(())
}
fn start_entry(connection: &Connection, system: &Record) -> Result<()> {
    if integer(system, "file_status__15") == 0 {
        defaults::initialize(connection)?;
    }
    connection.execute("UPDATE system SET file_status__16=1,file_status__19=1,file_status__10=CASE WHEN stk_audit_used=1 THEN 1 ELSE file_status__10 END WHERE slot=1",[])?;
    Ok(())
}
fn entry_request(
    state: &AppState,
    connection: &Connection,
    system: &Record,
    input: &Record,
    invoice: Option<i64>,
) -> Result<Value> {
    ready(system)?;
    entry_stores(state, connection, system)?;
    let answer = runtime::atomic(connection, || {
        start_entry(connection, system)?;
        enter(connection, system, input, invoice)
    });
    if let Err(error) = &answer {
        if error.code == "TYPE_ZERO_RESTARTS" || error.code == "ABORTED_ON_WARNING" {
            runtime::atomic(connection, || start_entry(connection, system))?;
        } else if integer(system, "file_status__15") == 0 {
            // Refusing a screen leaves its first-use analysis rows, but does not save menu flags.
            runtime::atomic(connection, || {
                defaults::initialize(connection)?;
                runtime::save(connection, "system", system, false, "slot")
            })?;
        }
    }
    answer
}
fn header(connection: &Connection, invoice: i64) -> Result<Record> {
    runtime::one(
        connection,
        "SELECT * FROM invoice.invoice_header WHERE ih_invoice=? AND ih_letter=''",
        &[SqlValue::Integer(invoice)],
    )?
    .ok_or_else(|| Error::refusal("SL194", "SL194 Invoice Not Found!!!!"))
}
/// Read an invoice's physically stored lines in record-key order.
pub fn lines(connection: &Connection, invoice: i64) -> Result<Vec<Record>> {
    runtime::rows(
        connection,
        "SELECT * FROM invoice.invoice_line WHERE il_invoice=? AND il_letter='' ORDER BY il_line",
        &[SqlValue::Integer(invoice)],
    )
}
fn customer(connection: &Connection, key: &str, amend: bool) -> Result<Record> {
    runtime::one(
        connection,
        "SELECT * FROM salesled.salesled WHERE sales_key=?",
        &[SqlValue::Text(key.into())],
    )?
    .ok_or_else(|| {
        Error::refusal(
            if amend {
                "CUSTOMER_NOT_FOUND"
            } else {
                "NO_SUCH_CUSTOMER"
            },
            if amend { "" } else { "No such Customer" },
        )
    })
}
fn find_stock(connection: &Connection, key: &str) -> Result<Record> {
    runtime::one(
        connection,
        if key.len() <= 7 {
            "SELECT * FROM stockctl.stockctl WHERE stock_abrev_key=?"
        } else {
            "SELECT * FROM stockctl.stockctl WHERE stock_key=?"
        },
        &[SqlValue::Text(key.into())],
    )?
    .ok_or_else(|| Error::refusal("ITEM_NOT_ON_FILE", "Not on File"))
}
/// Validate and store an invoice, its stock changes, and audit records.
pub async fn create(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    validate(&input, false)?;
    state
        .sales(&headers, |connection, system| {
            entry_request(&state, connection, system, &input, None)
        })
        .map(Json)
}
/// Amend an existing invoice through the same entry calculations.
pub async fn amend(
    State(state): State<Arc<AppState>>,
    Path(invoice): Path<i64>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    validate(&input, true)?;
    if !(0..100_000_000).contains(&invoice) {
        return Err(Error::validation("Invalid invoice number"));
    }
    state
        .sales(&headers, |connection, system| {
            entry_request(&state, connection, system, &input, Some(invoice))
        })
        .map(Json)
}
/// Read the invoice amendment screen's header without changing stored records.
pub async fn get(
    State(state): State<Arc<AppState>>,
    Path(invoice): Path<i64>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    if !(0..100_000_000).contains(&invoice) {
        return Err(Error::validation("Invalid invoice number"));
    }
    state.sales(&headers,|connection,system| {
        ready(system)?; runtime::attach(connection,&state.data,"invoice",true).map_err(|_|Error::refusal("CUSTOMER_NOT_FOUND",""))?;
        let row=header(connection,invoice)?;
        Ok(json!({"invoice":invoice,"date":iso_day(integer(&row,"ih_date")),"customer":customer_key(&row),"reference":text(&row,"ih_ref"),"order":text(&row,"ih_order"),"type":kind(integer(&row,"ih_type"))}))
    }).map(Json)
}
fn enter(
    connection: &Connection,
    system: &Record,
    input: &Record,
    old: Option<i64>,
) -> Result<Value> {
    let previous = old.map(|n| header(connection, n)).transpose()?;
    let invoice = old.unwrap_or(integer(system, "next_invoice"));
    let key = if input.contains_key("customer") {
        text(input, "customer").to_ascii_uppercase()
    } else {
        previous.as_ref().map(customer_key).unwrap_or_default()
    };
    let date = if input.contains_key("date") {
        date_number(text(input, "date")).ok_or_else(|| {
            let raw = text(input, "date");
            Error::refusal(
                "INVALID_DATE",
                &format!("{}/{}/{}", &raw[8..10], &raw[5..7], &raw[..4]),
            )
        })?
    } else {
        previous
            .as_ref()
            .map(|h| integer(h, "ih_date"))
            .unwrap_or(integer(system, "run_date"))
    };
    let cust = customer(connection, &key, old.is_some())?;
    let typ = get_int(
        input,
        "type",
        previous
            .as_ref()
            .map(|h| integer(h, "ih_type"))
            .unwrap_or(2),
    );
    if typ == 0 {
        return Err(Error::refusal("TYPE_ZERO_RESTARTS", ""));
    }
    if typ == 3 {
        return Err(Error::refusal("CREDIT_NOTES_NOT_DRIVEN", ""));
    }
    if typ > 4 {
        return Err(Error::refusal("TYPE_REJECTED", "0"));
    }
    let mut warnings = Vec::new();
    if typ == 2 || old.is_some() && typ == 1 {
        let balance = number(&cust, "sales_current") - number(&cust, "sales_unapplied");
        if balance > Decimal::ZERO
            && integer(system, "run_date") - integer(&cust, "sales_last_inv")
                > integer(&cust, "sales_credit")
        {
            warnings.push("Overdue Balance <<<");
        }
        if balance > Decimal::from(integer(&cust, "sales_limit")) {
            warnings.push("Balance Exceeds Credit Limit <<<");
        }
        if integer(&cust, "sales_credit") == 0 || integer(&cust, "sales_limit") == 0 {
            warnings.push("No Longer an Account Customer <<<");
        }
    }
    if input.get("abortOnWarning").and_then(Value::as_bool) == Some(true) && !warnings.is_empty() {
        return Err(Error::refusal("ABORTED_ON_WARNING", &warnings.join(" / ")));
    }
    let line_inputs = input
        .get("lines")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let prior_lines = if old.is_some() {
        lines(connection, invoice)?
    } else {
        Vec::new()
    };
    if old.is_some() && !input.contains_key("lines") {
        return Err(Error::refusal("NO_LINES", ""));
    }
    if line_inputs.is_empty() {
        return Err(Error::refusal("NO_LINES", ""));
    }
    let mut net = Decimal::ZERO;
    let mut vat = Decimal::ZERO;
    let mut priced = Vec::new();
    let mut stored = Vec::new();
    let mut vat_code = 0;
    let mut final_page_tail = (Decimal::ZERO, Decimal::ZERO);
    for (index, value) in line_inputs.iter().enumerate() {
        let line = value
            .as_object()
            .ok_or_else(|| Error::validation("Invalid line"))?;
        if !line.contains_key("item")
            && let Some(prior) = prior_lines.get(index)
        {
            // Keeping the product leaves sl920 in its existing-line quantity loop.
            return Err(Error::refusal(
                "AMEND_QUANTITY_LOOP",
                &format!("{:05}", integer(prior, "il_qty")),
            ));
        }
        let item = text(line, "item").to_ascii_uppercase();
        let stock = find_stock(connection, &item)?;
        let qty = get_int(line, "quantity", integer(&stock, "stock_held"));
        if qty == 0 {
            return Err(Error::refusal("ZERO_QUANTITY", ""));
        }
        if qty > integer(&stock, "stock_held") {
            return Err(Error::refusal(
                "QUANTITY_ABOVE_STOCK_HELD",
                &format!("{:05}", integer(&stock, "stock_held") % 100000),
            ));
        }
        if old.is_some()
            && input.contains_key("lines")
            && let Some(prior) = prior_lines.get(index)
        {
            // sl920's unconditional jump after recomp-net returns to quantity even
            // when the entered quantity is unchanged.
            return Err(Error::refusal(
                "AMEND_QUANTITY_LOOP",
                &format!("{:05}", integer(prior, "il_qty")),
            ));
        }
        let unit = number(&stock, "stock_retail");
        let gross = Decimal::from(qty) * unit;
        if gross >= Decimal::from(10_000_000) {
            return Err(Error::refusal("SizEr", "SizEr"));
        }
        let discount = get_num(line, "discount", number(&cust, "sales_discount"));
        // COBOL's intermediate money fields truncate twice, rather than rounding discounts.
        let deduction = trunc(wrap(gross * discount) / Decimal::from(100), 2);
        let line_net = gross - deduction;
        vat_code = get_int(line, "vat", vat_code);
        if vat_code > 3 {
            return Err(Error::refusal("VAT_CODE_REJECTED", &vat_code.to_string()));
        }
        let line_vat = if vat_code == 0 {
            Decimal::ZERO
        } else {
            rounded(line_net * number(system, &format!("vat_rate_{vat_code}")) / Decimal::from(100))
        };
        net = wrap(net + line_net);
        vat = wrap(vat + line_vat);
        if (index + 1) % 7 == 0 {
            priced.push(json!({"item":"","description":"","quantity":"","unitPrice":null,"discount":null,"vat":""}));
        } else {
            priced.push(json!({"item":item,"description":text(&stock,"stock_desc"),"quantity":qty,"unitPrice":money(unit),"discount":format!("{discount:05.2}"),"vat":vat_code}));
        }
        let row=json!({"il_invoice":invoice,"il_letter":"","il_line":0,"il_product":item,"il_pa":format!("{}{}",text(&stock,"stock_sa_first"),text(&stock,"stock_sa_second")),"il_qty":(qty as i16) as i64,"il_type":typ.to_string(),"il_description":text(&stock,"stock_desc"),"il_net":money(line_net),"il_unit":money(unit),"il_discount":money(discount),"il_vat":money(line_vat),"il_vat_code":vat_code,"il_update":""}).as_object().cloned().unwrap();
        // Full seven-line screen pages lose their final two rows in the stored invoice.
        let full = (index / 7 + 1) * 7 <= line_inputs.len();
        if !full || index % 7 < 5 {
            stored.push(row);
        } else if index / 7 == (line_inputs.len() - 1) / 7 {
            final_page_tail.0 += line_net;
            final_page_tail.1 += line_vat;
        }
    }
    // Each new screen overwrites the prior page's final two table slots. Running totals
    // are recomputed only after an entered line, so an exactly full final page retains them.
    net = wrap(
        stored
            .iter()
            .map(|line| number(line, "il_net"))
            .sum::<Decimal>()
            + final_page_tail.0,
    );
    vat = wrap(
        stored
            .iter()
            .map(|line| number(line, "il_vat"))
            .sum::<Decimal>()
            + final_page_tail.1,
    );
    let days = if typ == 2 {
        get_int(input, "days", integer(&cust, "sales_credit"))
    } else if typ == 4 {
        integer(system, "pf_retention")
    } else {
        0
    };
    let carriage = get_num(input, "carriage", Decimal::ZERO);
    let computed_carriage_vat =
        rounded(carriage * number(system, "vat_rate_1") / Decimal::from(100));
    let carriage_vat = get_num(input, "carriageVat", computed_carriage_vat);
    let has_late =
        typ == 2 && integer(system, "sl_charges") == 1 && integer(&cust, "sales_late") == 1;
    let displayed_late = if has_late {
        get_num(
            input,
            "lateCharge",
            trunc(net / Decimal::from(10), 2).max(Decimal::from(4)),
        )
    } else {
        Decimal::ZERO
    };
    let late = displayed_late % Decimal::from(1000);
    let late_days = if has_late {
        get_int(input, "lateChargeDays", days)
    } else {
        0
    };
    let extra = if text(system, "extra_type").is_empty() {
        Decimal::ZERO
    } else {
        trunc(net * number(system, "extra_rate") / Decimal::from(100), 2)
    };
    let extra_vat = trunc(extra * number(system, "vat_rate_1") / Decimal::from(100), 2);
    let mut h=json!({"ih_invoice":invoice,"ih_letter":"","ih_test":0,"ih_nos":&key[..6.min(key.len())],"ih_check":key.as_bytes().get(6).map(|n|(n-b'0')as i64).unwrap_or(0),"ih_date":date,"ih_order":text(input,"order"),"ih_type":typ,"ih_ref":text(input,"reference"),"ih_description":"","ih_p_c":"0.00","ih_net":money(net),"ih_extra":money(extra),"ih_carriage":money(carriage),"ih_vat":money(vat),"ih_discount":"0.00","ih_e_vat":money(extra_vat),"ih_c_vat":money(carriage_vat),"ih_status":"P","ih_status_p":"","ih_status_l":"","ih_status_c":"","ih_status_a":"","ih_status_i":"","ih_lines":stored.len(),"ih_deduct_days":late_days,"ih_deduct_amt":money(late),"ih_deduct_vat":"0.00","ih_days":days}).as_object().cloned().unwrap();
    if let Some(prev) = &previous {
        for (name, col) in [("reference", "ih_ref"), ("order", "ih_order")] {
            if !input.contains_key(name) {
                h.insert(col.into(), prev[col].clone());
            }
        }
        connection.execute(
            "DELETE FROM invoice.invoice_header WHERE ih_invoice=?",
            [invoice],
        )?;
        connection.execute(
            "DELETE FROM invoice.invoice_line WHERE il_invoice=?",
            [invoice],
        )?;
    }
    runtime::save(connection, "invoice.invoice_header", &h, true, "ih_invoice")?;
    for (index, row) in stored.iter_mut().enumerate() {
        row.insert("il_line".into(), json!(index + 1));
        runtime::save(connection, "invoice.invoice_line", row, true, "il_invoice")?;
    }
    if old.is_none() {
        for row in &stored {
            deduct(connection, system, &h, row)?;
        }
        connection.execute("UPDATE system SET next_invoice=next_invoice+1,first_sl_inv=CASE WHEN first_sl_inv=0 THEN ?1 ELSE first_sl_inv END,s_flag_i=1 WHERE slot=1",[invoice])?;
    }
    let total_net = wrap(net + extra + carriage + late);
    let total_vat = wrap(vat + extra_vat + carriage_vat);
    Ok(
        json!({"invoice":invoice,"customer":key,"type":kind(typ),"lines":priced,"warnings":warnings,"net":money(net),"vat":money(vat),"gross":money(wrap(net+vat)),"days":days,"carriage":money(carriage),"carriageVat":money(if has_late{carriage_vat}else{computed_carriage_vat}),"lateCharge":if has_late{json!(money(displayed_late))}else{Value::Null},"lateChargeDays":if has_late{json!(days)}else{Value::Null},"totalNet":if has_late{json!(money(total_net))}else{Value::Null},"totalVat":if has_late{json!(money(total_vat))}else{Value::Null},"total":if has_late{json!(money(wrap(total_net+total_vat)))}else{Value::Null}}),
    )
}
fn deduct(connection: &Connection, system: &Record, h: &Record, row: &Record) -> Result<()> {
    if text(system, "sl_stock_link") != "Y" {
        return Ok(());
    }
    let mut stock = find_stock(connection, text(row, "il_product"))?;
    let qty = integer(row, "il_qty");
    let typ = integer(h, "ih_type");
    let delta = if typ == 1 || typ == 2 { -qty } else { 0 };
    let remaining = integer(&stock, "stock_held") + delta;
    let held = remaining.max(0);
    if remaining < 0 {
        let presales = integer(&stock, "stock_pre_sales") - remaining;
        stock.insert("stock_pre_sales".into(), json!(presales));
    }
    stock.insert("stock_held".into(), json!(held));
    let value = Decimal::from(held) * number(&stock, "stock_cost");
    put(&mut stock, "stock_value", value);
    runtime::save(connection, "stockctl.stockctl", &stock, false, "stock_key")?;
    if integer(system, "stk_audit_used") == 1 {
        let ordinal: i64 = connection.query_row(
            "SELECT COALESCE(MAX(ordinal),0)+1 FROM staudit.staudit",
            [],
            |r| r.get(0),
        )?;
        let audit=json!({"ordinal":ordinal,"audit_type":3,"audit_stock_key":text(row,"il_product"),"audit_desc":text(row,"il_description"),"audit_transaction_qty":qty,"audit_unit_cost":"0.0000","audit_stock_value_change":money(trunc(Decimal::from(delta)*number(&stock,"stock_cost"),2)),"audit_reverse_transaction":0,"audit_no":integer(system,"stk_audit_no"),"audit_invoice_po":integer(h,"ih_invoice"),"audit_cr_for_invoice":0,"audit_process_date":display_day(integer(h,"ih_date"))}).as_object().cloned().unwrap();
        runtime::save(connection, "staudit.staudit", &audit, true, "ordinal")?;
        connection.execute("UPDATE system SET stk_activity_rep_run=0 WHERE slot=1", [])?;
    }
    Ok(())
}
/// Itemised invoice net, VAT and gross amounts, including all charges.
pub fn amounts(h: &Record) -> (Decimal, Decimal, Decimal) {
    let net = number(h, "ih_net")
        + number(h, "ih_extra")
        + number(h, "ih_carriage")
        + number(h, "ih_discount")
        + number(h, "ih_deduct_amt");
    let vat = number(h, "ih_vat")
        + number(h, "ih_e_vat")
        + number(h, "ih_c_vat")
        + number(h, "ih_deduct_vat");
    (net, vat, net + vat)
}
fn all_headers(connection: &Connection) -> Result<Vec<Record>> {
    runtime::rows(
        connection,
        "SELECT * FROM invoice.invoice_header ORDER BY ih_invoice,ih_letter",
        &[],
    )
}
/// Print pending invoices and mark them printed in a single store transaction.
pub async fn print(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    if !input.is_empty() {
        return Err(Error::validation("Unknown print field"));
    }
    state.sales(&headers,|connection,system| {
        ready(system)?;
        for (name,write) in [("invoice",true),("salesled",false),("delivery",false)]{runtime::attach(connection,&state.data,name,write)?;}
        let (answer,bytes)=runtime::atomic(connection,|| {
            let mut invoices=Vec::new(); let mut printer=invoice_print::InvoicePrinter::new(system);
            for h in all_headers(connection)? {
                if text(&h,"ih_status")!="P" {continue;}
                let rows=lines(connection,integer(&h,"ih_invoice"))?;
                let cust=customer(connection,&customer_key(&h),false)?;
                printer.invoice(connection,system,&h,&cust,&rows)?;
                for (page_index,page_rows) in rows.chunks(25).enumerate() {
                let printed_lines=page_rows.iter().filter_map(|r| {
                    if number(r,"il_vat")==Decimal::ZERO || !number(r,"il_discount").is_zero(){return None;}
                    Some(json!({"item":text(r,"il_product"),"description":text(r,"il_description").chars().take(30).collect::<String>(),"quantity":integer(r,"il_qty"),"unitPrice":money(number(r,"il_unit")),"discount":if number(r,"il_discount").is_zero(){Value::Null}else{json!(money(number(r,"il_discount")))},"net":money(number(r,"il_net")),"vat":money(number(r,"il_vat"))}))
                }).collect::<Vec<_>>();
                let mut page=json!({"invoice":integer(&h,"ih_invoice"),"lines":printed_lines,"order":text(&h,"ih_order"),"reference":text(&h,"ih_ref"),"account":customer_key(&h)});
                if (page_index+1)*25>=rows.len(){page["totalDue"]=json!(money(amounts(&h).2));}
                invoices.push(page);
                }
                connection.execute("UPDATE invoice.invoice_header SET ih_status='I',ih_status_l='L' WHERE ih_invoice=?",[integer(&h,"ih_invoice")])?;
            }
            connection.execute("UPDATE system SET first_sl_inv=0 WHERE slot=1",[])?;
            Ok((json!({"invoices":invoices}),printer.finish()))
        })?;
        invoice_print::write(&state.data,"prt-2",&bytes)?; Ok(answer)
    }).map(Json)
}
/// Report unposted invoices and their VAT reconciliation without posting them.
pub async fn proof(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    if !input.is_empty() {
        return Err(Error::validation("Unknown proof field"));
    }
    state.sales(&headers,|connection,system| {
        if integer(system,"file_status__16")==0 {return Err(Error::refusal("SL120","SL120 No Transactions to proof! ...Press return for menu."));}
        runtime::attach(connection,&state.data,"invoice",false)?;runtime::attach(connection,&state.data,"salesled",false)?;
        let mut entries=Vec::new();let mut totals=[[Decimal::ZERO;7];3];let mut vats=[[Decimal::ZERO;5];3];
        for h in all_headers(connection)? {
            let typ=integer(&h,"ih_type");if typ==4 || text(&h,"ih_status").eq_ignore_ascii_case("z"){continue;}
            let group=(typ-1) as usize;
            let key=customer_key(&h);let cust=customer(connection,&key,false)?;
            let (net,vat,gross)=amounts(&h);
            let mut e=json!({"number":integer(&h,"ih_invoice"),"date":iso_day(integer(&h,"ih_date")),"customer":key,"name":text(&cust,"sales_name").chars().take(25).collect::<String>(),"type":report_kind(typ),"goods":money(number(&h,"ih_net")),"net":money(net),"vat":money(vat),"gross":money(gross),"analysis":[]});
            let mut analysis=Vec::new();
            for line in lines(connection,integer(&h,"ih_invoice"))? {let code=integer(&line,"il_vat_code"); if code>0 {vats[group][(code-1) as usize]+=number(&line,"il_vat");}analysis.push(json!({"code":text(&line,"il_pa"),"value":money(number(&line,"il_net")),"vat":code}));}
            e["analysis"]=json!(analysis);
            for (col,name) in [("ih_deduct_amt","lateCharge"),("ih_discount","discount"),("ih_carriage","carriage"),("ih_extra","extra")] {if !number(&h,col).is_zero(){e[name]=json!(money(number(&h,col)));}}
            let values=[number(&h,"ih_net"),number(&h,"ih_discount")+number(&h,"ih_extra"),number(&h,"ih_deduct_amt"),number(&h,"ih_carriage"),net,vat,gross];for (i,n) in values.iter().enumerate(){totals[group][i]+=n;}
            vats[group][0]+=number(&h,"ih_c_vat")+number(&h,"ih_e_vat");entries.push(e);
        }
        let mut total_json=serde_json::Map::new();for (group,name) in ["Receipts","Invoices","Credit Notes"].iter().enumerate(){let mut row=Record::new();for (i,col) in ["goods","discount","promptPay","carriage","net","vat","gross"].iter().enumerate(){row.insert((*col).into(),json!(money(totals[group][i])));}total_json.insert((*name).into(),json!(row));}
        let mut vat_json=Vec::new();let count=if number(system,"vat_rate_4").is_zero()&&number(system,"vat_rate_5").is_zero(){3}else{5};
        for (i, receipts) in vats[0].iter().enumerate().take(count) {vat_json.push(json!({"code":i+1,"rate":money(number(system,&format!("vat_rate_{}",i+1))),"receipts":money(*receipts),"invoices":money(vats[1][i]),"creditNotes":money(vats[2][i])}));}
        let mut answer=json!({"entries":entries,"totals":total_json,"vat":vat_json});
        invoice_print::write(&state.data,"prt-1",&invoice_print::proof(system,&answer))?;
        for entry in answer["entries"].as_array_mut().into_iter().flatten() {
            if let Some(analysis) = entry["analysis"].as_array_mut() { analysis.truncate(1); }
            if let Some(fields) = entry.as_object_mut() { fields.remove("carriage"); fields.remove("extra"); }
        }
        Ok(answer)
    }).map(Json)
}
fn add_value(connection: &Connection, group: &str, amount: Decimal, count: i64) -> Result<()> {
    if group.is_empty() {
        return Err(Error::store("Missing sales analysis group"));
    }
    for code in [group, &group[..1]] {
        let mut row = runtime::one(
            connection,
            "SELECT * FROM value.value WHERE va_system='S' AND va_first=? AND va_second=?",
            &[
                SqlValue::Text(code[..1].into()),
                SqlValue::Text(code[1..].into()),
            ],
        )?;
        if row.is_none() {
            connection.execute("INSERT INTO analysis.analysis (pa_system,pa_first,pa_second,pa_gl,pa_desc,pa_print) VALUES ('S',?1,?2,0,'Emergency Name','') ON CONFLICT DO NOTHING",[&code[..1],&code[1..]])?;
            connection.execute("INSERT INTO value.value (va_system,va_first,va_second,va_gl,va_desc,va_print,va_t_this,va_t_last,va_t_year,va_v_this,va_v_last,va_v_year) SELECT pa_system,pa_first,pa_second,pa_gl,pa_desc,pa_print,0,0,0,'0.00','0.00','0.00' FROM analysis.analysis WHERE pa_system='S' AND pa_first=?1 AND pa_second=?2",[&code[..1],&code[1..]])?;
            row = runtime::one(
                connection,
                "SELECT * FROM value.value WHERE va_system='S' AND va_first=? AND va_second=?",
                &[
                    SqlValue::Text(code[..1].into()),
                    SqlValue::Text(code[1..].into()),
                ],
            )?;
        }
        if let Some(mut row) = row {
            for field in ["va_v_this", "va_v_year"] {
                let n = number(&row, field) + amount;
                put(&mut row, field, n);
            }
            for field in ["va_t_this", "va_t_year"] {
                let n = integer(&row, field) + count;
                row.insert(field.into(), json!(n));
            }
            connection.execute("UPDATE value.value SET va_v_this=?,va_v_year=?,va_t_this=?,va_t_year=? WHERE va_system='S' AND va_first=? AND va_second=?",rusqlite::params![text(&row,"va_v_this"),text(&row,"va_v_year"),integer(&row,"va_t_this"),integer(&row,"va_t_year"),text(&row,"va_first"),text(&row,"va_second")])?;
        }
        if code.len() == 1 {
            break;
        }
    }
    Ok(())
}
/// Extract printed invoices and, when confirmed, post the sales ledger atomically.
pub async fn post(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    for (field, value) in &input {
        if field != "confirm" || !value.as_str().is_some_and(|s| runtime::ascii(s, 3)) {
            return Err(Error::validation("Invalid posting confirmation"));
        }
    }
    let confirm = if input.contains_key("confirm") {
        text(&input, "confirm").to_ascii_uppercase()
    } else {
        "YES".into()
    };
    if confirm != "YES" && confirm != "NO" {
        return Err(Error::refusal("NOT_POSTED", ""));
    }
    state.sales(&headers,|connection,system| {
        defaults::ensure_stock_defaults(connection,&state.data,system)?;
        for (name,write) in [("invoice",true),("openitm2",true)] {runtime::attach(connection,&state.data,name,write)?;}
        if integer(system,"file_status__15")!=0 {runtime::attach(connection,&state.data,"analysis",true)?;runtime::attach(connection,&state.data,"value",true)?;}
        if confirm=="YES" {
            runtime::attach(connection,&state.data,"salesled",true).map_err(|_|Error::refusal("SL135",if state.data.join("salesled.db").exists(){"SL135 Error On Re/write Sales File  30 Permanent Error / SL002 Note error and hit return"}else{"SL135 Error On Re/write Sales File  35 File Not Found / SL002 Note error and hit return"}))?;
            runtime::attach(connection,&state.data,"openitm3",true)?;
            if integer(system,"level_1")==1 {runtime::attach(connection,&state.data,"batch",true)?;runtime::attach(connection,&state.data,"posting",true)?;}
        }
        let (answer,bytes)=runtime::atomic(connection,||post_run(connection,system,&confirm))?;
        if let Some(bytes)=bytes {invoice_print::write(&state.data,"prt-1",&bytes)?;}
        Ok(answer)
    }).map(Json)
}
fn post_run(
    connection: &Connection,
    system: &Record,
    confirm: &str,
) -> Result<(Value, Option<Vec<u8>>)> {
    let mut messages = Vec::new();
    let mut specials = [(Decimal::ZERO, 0i64); 4];
    let mut header_analysed = false;
    for h in all_headers(connection)? {
        if integer(&h, "ih_type") == 4 {
            continue;
        }
        if text(&h, "ih_status") == "P" || text(&h, "ih_status_l") != "L" {
            if messages.is_empty() {
                messages.push("SL122 Unprinted Invoices Exist. Correct & Run Again");
                messages.push("SL002 Note error and hit return");
            }
            continue;
        }
        let typ = integer(&h, "ih_type");
        if !text(&h, "ih_status").eq_ignore_ascii_case("z") {
            let mut oi=json!({"oi_nos":text(&h,"ih_nos"),"oi_check":integer(&h,"ih_check"),"oi_invoice":integer(&h,"ih_invoice"),"oi_date":integer(&h,"ih_date"),"oi_b_nos":0,"oi_b_item":0,"oi_type":typ,"oi_description":text(&h,"ih_order"),"oi_hold_flag":"","oi_unapl":"","oi_paid":"0.00","oi_status":0,"oi_deduct_days":integer(&h,"ih_deduct_days"),"oi_deduct_amt":text(&h,"ih_deduct_amt"),"oi_deduct_vat":text(&h,"ih_deduct_vat"),"oi_days":0,"oi_cr":0,"oi_applied":"","oi_date_cleared":0}).as_object().cloned().unwrap();
            for suffix in [
                "p_c", "net", "extra", "carriage", "vat", "discount", "e_vat", "c_vat",
            ] {
                oi.insert(format!("oi_{suffix}"), h[&format!("ih_{suffix}")].clone());
            }
            let ordinal: i64 = connection.query_row(
                "SELECT COALESCE(MAX(ordinal),0)+1 FROM openitm2.openitm2",
                [],
                |r| r.get(0),
            )?;
            oi.insert("ordinal".into(), json!(ordinal));
            runtime::save(connection, "openitm2.openitm2", &oi, true, "ordinal")?;
            connection.execute(
            "UPDATE invoice.invoice_header SET ih_status='Z',ih_status_a='A' WHERE ih_invoice=?",
            [integer(&h, "ih_invoice")],
        )?;
            if typ == 2 {
                let mut sys4 =
                    runtime::one(connection, "SELECT * FROM system_4 WHERE slot=4", &[])?
                        .ok_or_else(|| Error::store("Missing system totals"))?;
                let n = number(&sys4, "sl_invoices_this_month") + amounts(&h).2;
                put(&mut sys4, "sl_invoices_this_month", n);
                runtime::save(connection, "system_4", &sys4, false, "slot")?;
            }
        }
        // The 134-byte header does not hold ih-update. sl055 retains its first
        // header's analysis flag in memory when reading later headers in this run.
        if !header_analysed {
            let vat = number(&h, "ih_vat") + number(&h, "ih_c_vat") + number(&h, "ih_e_vat");
            let vi = if typ == 1 { 1 } else { 0 };
            if !vat.is_zero() {
                specials[vi].0 += vat;
                specials[vi].1 += 1;
            }
            for (i, col) in [(2, "ih_carriage"), (3, "ih_deduct_amt")] {
                let n = number(&h, col);
                if !n.is_zero() {
                    specials[i].0 += n;
                    specials[i].1 += 1;
                }
            }
            header_analysed = true;
        }
        for line in lines(connection, integer(&h, "ih_invoice"))? {
            if text(&line, "il_update") == "Z" {
                continue;
            }
            add_value(connection, text(&line, "il_pa"), number(&line, "il_net"), 1)?;
            connection.execute(
                "UPDATE invoice.invoice_line SET il_update='Z' WHERE il_invoice=? AND il_line=?",
                [integer(&line, "il_invoice"), integer(&line, "il_line")],
            )?;
        }
    }
    for (i, code) in ["vo", "vp", "zc", "zd"].iter().enumerate() {
        add_value(connection, code, specials[i].0, specials[i].1)?;
    }
    connection.execute("UPDATE system SET file_status__18=1 WHERE slot=1", [])?;
    if confirm == "NO" {
        return Ok((json!({"messages":messages,"posting":null}), None));
    }
    let mut entries = Vec::new();
    let mut totals = [[Decimal::ZERO; 3]; 3];
    let batch = integer(system, "next_batch");
    let start = integer(system, "postings") + 1;
    let mut slot = start;
    let mut batch_items = 0;
    for oi in runtime::rows(
        connection,
        "SELECT * FROM openitm2.openitm2 ORDER BY ordinal",
        &[],
    )? {
        let key = format!("{}{}", text(&oi, "oi_nos"), integer(&oi, "oi_check"));
        let mut cust = customer(connection, &key, false)?;
        let typ = integer(&oi, "oi_type");
        let group = (typ - 1) as usize;
        let goods = number(&oi, "oi_net") + number(&oi, "oi_extra");
        let net = goods
            + number(&oi, "oi_carriage")
            + number(&oi, "oi_discount")
            + number(&oi, "oi_deduct_amt");
        let vat = number(&oi, "oi_vat")
            + number(&oi, "oi_c_vat")
            + number(&oi, "oi_e_vat")
            + number(&oi, "oi_deduct_vat");
        let gross = net + vat;
        let old = number(&cust, "sales_current") - number(&cust, "sales_unapplied");
        let activity = integer(&cust, "sales_activety") + 1;
        let average = trunc(
            (Decimal::from(integer(&cust, "sales_activety") * integer(&cust, "sales_average"))
                + trunc(goods, 0))
                / Decimal::from(activity),
            0,
        );
        cust.insert("sales_activety".into(), json!(activity % 10000));
        cust.insert(
            "sales_average".into(),
            json!(average.to_string().parse::<i64>().unwrap_or(0)),
        );
        // Quarter zero aliases sales-last in the original OCCURS layout.
        let quarter = integer(system, "current_quarter");
        let turnover = if quarter == 0 {
            "sales_last".into()
        } else {
            format!("turnover_q{quarter}")
        };
        let turnover_value = number(&cust, &turnover) + goods;
        put(&mut cust, &turnover, turnover_value);
        if typ == 2 {
            let current = number(&cust, "sales_current") + gross;
            put(&mut cust, "sales_current", current);
        }
        cust.insert("sales_last_inv".into(), oi["oi_date"].clone());
        if typ == 1 {
            cust.insert("sales_last_pay".into(), oi["oi_date"].clone());
        }
        if integer(&cust, "sales_status") == 0 {
            cust.insert("sales_status".into(), json!(1));
        }
        runtime::save(connection, "salesled.salesled", &cust, false, "sales_key")?;
        let new_balance = number(&cust, "sales_current") - number(&cust, "sales_unapplied");
        let mut stored = oi.clone();
        stored.remove("ordinal");
        runtime::save(connection, "openitm3.openitm3", &stored, true, "oi_invoice")?;
        entries.push(json!({"number":integer(&oi,"oi_invoice"),"date":iso_day(integer(&oi,"oi_date")),"customer":key,"name":text(&cust,"sales_name").chars().take(25).collect::<String>(),"type":report_kind(typ),"oldBalance":money(old),"newBalance":money(new_balance),"deduction":null,"net":money(net),"vat":money(vat),"gross":money(gross)}));
        totals[group][0] += net;
        totals[group][1] += vat;
        totals[group][2] += gross;
        if integer(system, "level_1") == 1 {
            batch_items += 1;
            let date = display_day(integer(&oi, "oi_date"));
            let post=json!({"slot":slot,"batch":batch,"post_number":batch_items,"post_code":"SL","post_date":format!("{}{}",&date[..6],&date[8..]),"post_dr":integer(system,"s_debtors"),"dr_pc":0,"post_cr":integer(system,"sl_sales_ac"),"cr_pc":0,"post_amount":money(net),"post_legend":format!("{} : {}",integer(&oi,"oi_invoice"),text(&cust,"sales_name")).chars().take(32).collect::<String>(),"vat_ac":integer(system,"vat_ac"),"vat_pc":0,"post_vat_side":"CR","vat_amount":money(vat)}).as_object().cloned().unwrap();
            runtime::save(connection, "posting.posting", &post, true, "slot")?;
            slot += 1;
        }
    }
    if integer(system, "level_1") == 1 {
        let net = totals.iter().map(|r| r[0]).sum::<Decimal>();
        let vat = totals.iter().map(|r| r[1]).sum::<Decimal>();
        let row=json!({"ledger":3,"batch_nos":batch,"items":batch_items,"batch_status":0,"cleared_status":0,"bcycle":integer(system,"cyclea"),"entered":integer(system,"run_date"),"proofed":0,"posted":0,"stored":0,"input_gross":money(net),"input_vat":money(vat),"actual_gross":money(net),"actual_vat":money(vat),"description":"Sales Ledger Invoices","bdefault":0,"convention":"CR","batch_def_ac":0,"batch_def_pc":0,"batch_def_code":"SL","batch_def_vat":"O","batch_start":start}).as_object().cloned().unwrap();
        runtime::save(connection, "batch.batch", &row, true, "batch_nos")?;
        connection.execute(
            "UPDATE system SET next_batch=next_batch+1,postings=? WHERE slot=1",
            [slot],
        )?;
    }
    connection.execute("DELETE FROM openitm2.openitm2", [])?;
    connection.execute("UPDATE system SET file_status__18=0,file_status__19=1,s_flag_i=2,s_flag_a=1,oi_3_flag='Y' WHERE slot=1",[])?;
    let mut total_json = Record::new();
    for (group, name) in ["Receipts", "Invoices", "Credit Notes"].iter().enumerate() {
        total_json.insert((*name).into(),json!({"net":money(totals[group][0]),"vat":money(totals[group][1]),"gross":money(totals[group][2])}));
    }
    total_json.insert("lateDeductions".into(), json!("0.00"));
    let mut posting = json!({"entries":entries,"totals":total_json});
    let bytes = invoice_print::posting(system, &posting);
    // Credit-balance CR suffixes are printed, but are not recognized as entry rows by the legacy driver.
    posting["entries"].as_array_mut().unwrap().retain(|entry| {
        !crate::cash_print::dec(&entry["oldBalance"]).is_sign_negative()
            && !crate::cash_print::dec(&entry["newBalance"]).is_sign_negative()
    });
    Ok((json!({"messages":messages,"posting":posting}), Some(bytes)))
}
