//! Invoice entry, amendment, printing, proof and atomic ledger posting.
use crate::store::{self, Error, Record, Stores, number, text};
use chrono::{Duration, NaiveDate, Utc};
use rust_decimal::{Decimal, RoundingStrategy, prelude::ToPrimitive};
use serde_json::{Value, json};
use std::{path::Path, str::FromStr};
type Result<T> = std::result::Result<T, Error>;
fn dec(value: &str) -> Decimal {
    Decimal::from_str(value).unwrap_or_default()
}
fn amount(record: &Record, field: &str) -> Decimal {
    dec(text(record, field))
}
fn money(value: Decimal) -> String {
    format!(
        "{:.2}",
        value.round_dp_with_strategy(2, RoundingStrategy::ToZero)
    )
}
fn rounded(value: Decimal) -> Decimal {
    value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
}
fn put(record: &mut Record, field: &str, value: impl Into<Value>) {
    record.insert(field.into(), value.into());
}
fn add(record: &mut Record, field: &str, value: Decimal) {
    let total = amount(record, field) + value;
    put(record, field, money(total));
}
fn integer(body: &Value, key: &str, default: i64, digits: u32) -> Result<i64> {
    let Some(value) = body.get(key) else {
        return Ok(default);
    };
    if value.is_null() {
        return Ok(0);
    }
    let result = value.as_i64().ok_or_else(Error::validation)?;
    if result < 0 || result >= 10_i64.pow(digits) {
        return Err(Error::validation());
    }
    Ok(result)
}
fn input_money(body: &Value, key: &str, default: Decimal, digits: usize) -> Result<Decimal> {
    let Some(value) = body.get(key) else {
        return Ok(default);
    };
    if value.is_null() {
        return Ok(Decimal::ZERO);
    }
    let raw = value.as_str().ok_or_else(Error::validation)?.to_owned();
    let parts = raw.split('.').collect::<Vec<_>>();
    if parts.len() > 2
        || parts[0].len() > digits
        || !parts[0].bytes().all(|v| v.is_ascii_digit())
        || parts
            .get(1)
            .is_some_and(|p| p.len() > 2 || !p.bytes().all(|v| v.is_ascii_digit()))
    {
        return Err(Error::validation());
    }
    Decimal::from_str(&raw).map_err(|_| Error::validation())
}
fn string(body: &Value, key: &str, default: &str, width: usize) -> Result<String> {
    let Some(value) = body.get(key) else {
        return Ok(default.into());
    };
    if value.is_null() {
        return Ok(String::new());
    }
    let value = value.as_str().ok_or_else(Error::validation)?;
    if value.len() > width || !value.bytes().all(|v| (32..=126).contains(&v)) {
        return Err(Error::validation());
    }
    Ok(value.trim_end().into())
}
fn fields(body: &Value, allowed: &[&str]) -> Result<()> {
    let object = body.as_object().ok_or_else(Error::validation)?;
    if object.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(Error::validation());
    }
    Ok(())
}
fn date(day: i64) -> NaiveDate {
    NaiveDate::from_ymd_opt(1601, 1, 1).unwrap() + Duration::days(day - 1)
}
fn day(body: &Value, default: i64) -> Result<i64> {
    if !body.as_object().is_some_and(|o| o.contains_key("date")) {
        return Ok(default);
    }
    let raw = string(body, "date", "", 10)?;
    if !raw.is_empty()
        && (raw.len() != 10
            || !raw.bytes().enumerate().all(|(index, byte)| {
                if index == 4 || index == 7 {
                    byte == b'-'
                } else {
                    byte.is_ascii_digit()
                }
            }))
    {
        return Err(Error::validation());
    }
    let shown = if raw.len() == 10 {
        format!("{}/{}/{}", &raw[8..10], &raw[5..7], &raw[..4])
    } else {
        raw.clone()
    };
    let parsed = NaiveDate::parse_from_str(&raw, "%Y-%m-%d")
        .map_err(|_| Error::refusal("INVALID_DATE", &shown))?;
    Ok((parsed - NaiveDate::from_ymd_opt(1601, 1, 1).unwrap()).num_days() + 1)
}
fn one(
    connection: &rusqlite::Connection,
    sql: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Result<Record> {
    store::rows(connection, sql, args)?
        .pop()
        .ok_or_else(|| Error::refusal("STORE_ERROR", "Record missing"))
}
fn stock_lookup_sql(item: &str) -> &'static str {
    // Short product fields select only the abbreviation index, with no stock-key fallback.
    if item.len() <= 7 {
        "SELECT * FROM stockctl WHERE stock_abrev_key=?"
    } else {
        "SELECT * FROM stockctl WHERE stock_key=?"
    }
}
fn system(connection: &rusqlite::Connection) -> Result<Record> {
    one(connection, "SELECT * FROM system WHERE slot=1", &[])
}
pub(crate) fn blank(connection: &rusqlite::Connection, table: &str) -> Result<Record> {
    let mut result = Record::new();
    for column in store::rows(connection, &format!("PRAGMA table_info({table})"), &[])? {
        let key = text(&column, "name");
        put(
            &mut result,
            key,
            if text(&column, "type") == "INTEGER" {
                json!(0)
            } else {
                json!("")
            },
        );
    }
    Ok(result)
}
pub(crate) fn defaults(connection: &rusqlite::Connection) -> Result<()> {
    if !store::rows(connection, "SELECT * FROM analysis LIMIT 1", &[])?.is_empty() {
        return Ok(());
    }
    for (ledger, entries) in [
        (
            "P",
            vec![
                ("a", "", "Default Group", ""),
                ("a", "1", "Default Purchases", ""),
                ("v", "", "VAT Control", ""),
                ("v", "i", "VAT Input Invoices/CN's", ""),
                ("v", "j", "VAT Input Receipts", ""),
                ("z", "", "Computer Control", ""),
                ("z", "a", "Purchase Carriage Charge", "P&P"),
                ("z", "b", "Purchase Late Charges", "LCG"),
            ],
        ),
        (
            "S",
            vec![
                ("a", "", "Default Group", ""),
                ("a", "1", "Default Sales", ""),
                ("v", "", "VAT Control", ""),
                ("v", "o", "VAT Output Invoices/CN's", ""),
                ("v", "p", "VAT Output Receipts", ""),
                ("z", "", "Computer Control", ""),
                ("z", "c", "Sales Carriage Charges", "P&P"),
                ("z", "d", "Sales Late Charges", "LCG"),
            ],
        ),
    ] {
        for (first, second, desc, print) in entries {
            let record = json!({"pa_system":ledger,"pa_first":first,"pa_second":second,"pa_gl":0,"pa_desc":desc,"pa_print":print});
            store::insert(connection, "analysis", record.as_object().unwrap())?;
            let record = json!({"va_system":ledger,"va_first":first,"va_second":second,"va_gl":0,"va_desc":desc,"va_print":print,"va_t_this":0,"va_t_last":0,"va_t_year":0,"va_v_this":"0.00","va_v_last":"0.00","va_v_year":"0.00"});
            store::insert(connection, "value", record.as_object().unwrap())?;
        }
    }
    Ok(())
}
fn kind(header: &Record) -> &'static str {
    match number(header, "ih_type") {
        1 => "receipt",
        2 => "account",
        3 => "credit note",
        _ => "pro-forma",
    }
}
fn customer(header: &Record) -> String {
    format!("{}{}", text(header, "ih_nos"), number(header, "ih_check"))
}
fn header(connection: &rusqlite::Connection, invoice: i64) -> Result<Record> {
    store::rows(
        connection,
        "SELECT * FROM invoice_header WHERE ih_invoice=? ORDER BY ih_letter LIMIT 1",
        &[&invoice],
    )?
    .pop()
    .ok_or_else(|| Error::refusal("SL194", "SL194 Invoice Not Found!!!!"))
}
fn lines(connection: &rusqlite::Connection, invoice: i64) -> Result<Vec<Record>> {
    store::rows(
        connection,
        "SELECT * FROM invoice_line WHERE il_invoice=? ORDER BY il_line",
        &[&invoice],
    )
}
fn net(header: &Record) -> Decimal {
    ["ih_net", "ih_extra", "ih_carriage", "ih_deduct_amt"]
        .iter()
        .map(|key| amount(header, key))
        .sum()
}
fn vat(header: &Record) -> Decimal {
    ["ih_vat", "ih_e_vat", "ih_c_vat", "ih_deduct_vat"]
        .iter()
        .map(|key| amount(header, key))
        .sum()
}
/// Read the invoice header without changing its status.
pub fn get(data: &Path, invoice: i64) -> Result<Value> {
    let stores = Stores::open(
        data,
        &[
            ("system", true),
            ("invoice", false),
            ("salesled", false),
            ("delivery", false),
            ("analysis", false),
            ("stockctl", false),
        ],
    )?;
    let record = header(&stores.connection, invoice)?;
    // sl920 reads the customer before showing the rest of the invoice header.
    if store::rows(
        &stores.connection,
        "SELECT sales_key FROM salesled WHERE sales_key=?",
        &[&customer(&record).to_ascii_uppercase()],
    )?
    .is_empty()
    {
        return Err(Error::refusal("CUSTOMER_NOT_FOUND", ""));
    }
    stores
        .connection
        .execute("UPDATE system SET run_date=run_date", [])?;
    let result = json!({"invoice":invoice,"date":date(number(&record,"ih_date")).to_string(),"customer":customer(&record),"reference":text(&record,"ih_ref"),"order":text(&record,"ih_order"),"type":kind(&record)});
    stores.finish()?;
    Ok(result)
}
/// Store an invoice or amend its header, retaining the legacy quantity-loop refusal.
pub fn save(data: &Path, invoice: Option<i64>, body: &Value) -> Result<Value> {
    if invoice.is_some() {
        fields(
            body,
            &[
                "customer",
                "date",
                "reference",
                "order",
                "lines",
                "days",
                "carriage",
                "carriageVat",
                "lateCharge",
                "lateChargeDays",
                "extra",
                "extraVat",
            ],
        )?;
    }
    fields(
        body,
        &[
            "customer",
            "date",
            "reference",
            "order",
            "type",
            "lines",
            "days",
            "carriage",
            "carriageVat",
            "lateCharge",
            "lateChargeDays",
            "abortOnWarning",
            "creditFor",
            "extra",
            "extraVat",
        ],
    )?;
    let stores = Stores::open(
        data,
        &[
            ("system", true),
            ("salesled", false),
            ("delivery", false),
            ("invoice", true),
            ("stockctl", true),
            ("staudit", true),
            ("analysis", true),
            ("value", true),
            ("openitm3", false),
        ],
    )?;
    let connection = &stores.connection;
    defaults(connection)?;
    if invoice.is_none() {
        // sl910 initializes open items before entry, even when no invoice is stored.
        connection.execute("UPDATE system SET file_status__19=1 WHERE slot=1", [])?;
    }
    let result = (|| {
        let mut sys = system(connection)?;
        let mut record = if let Some(invoice) = invoice {
            header(connection, invoice)?
        } else {
            blank(connection, "invoice_header")?
        };
        let invoice_date = day(
            body,
            if invoice.is_some() {
                number(&record, "ih_date")
            } else {
                number(&sys, "run_date")
            },
        )?;
        let shown_customer = string(body, "customer", &customer(&record), 7)?;
        let code = shown_customer.to_ascii_uppercase();
        let account = store::rows(
            connection,
            "SELECT * FROM salesled WHERE sales_key=?",
            &[&code],
        )?
        .pop()
        .ok_or_else(|| {
            Error::refusal(
                if invoice.is_some() {
                    "CUSTOMER_NOT_FOUND"
                } else {
                    "NO_SUCH_CUSTOMER"
                },
                if invoice.is_some() {
                    ""
                } else {
                    "No such Customer"
                },
            )
        })?;
        let typ = integer(
            body,
            "type",
            if invoice.is_some() {
                number(&record, "ih_type")
            } else {
                2
            },
            1,
        )?;
        match typ {
            0 => return Err(Error::refusal("TYPE_ZERO_RESTARTS", "")),
            3 => return Err(Error::refusal("CREDIT_NOTES_NOT_DRIVEN", "")),
            1 | 2 | 4 => {}
            _ => return Err(Error::refusal("TYPE_REJECTED", "0")),
        }
        let mut warnings = Vec::<String>::new();
        if typ == 2 {
            let balance = amount(&account, "sales_current") - amount(&account, "sales_unapplied");
            if balance > Decimal::ZERO
                && number(&sys, "run_date") - number(&account, "sales_last_inv")
                    > number(&account, "sales_credit")
            {
                warnings.push("Overdue Balance <<<".into());
            }
            if balance > Decimal::from(number(&account, "sales_limit")) {
                warnings.push("Balance Exceeds Credit Limit <<<".into());
            }
            if number(&account, "sales_credit") == 0 || number(&account, "sales_limit") == 0 {
                warnings.push("No Longer an Account Customer <<<".into());
            }
        }
        if body
            .get("abortOnWarning")
            .is_some_and(|v| !v.is_boolean() && !v.is_null())
        {
            return Err(Error::validation());
        }
        if body.get("abortOnWarning").and_then(Value::as_bool) == Some(true) && !warnings.is_empty()
        {
            return Err(Error::refusal("ABORTED_ON_WARNING", &warnings.join(" / ")));
        }
        let invoice_no = invoice.unwrap_or(number(&sys, "next_invoice"));
        let old_lines = if invoice.is_some() {
            lines(connection, invoice_no)?
        } else {
            vec![]
        };
        let mut priced = Vec::new();
        let mut stored_lines = Vec::new();
        let mut total_net = Decimal::ZERO;
        let mut total_vat = Decimal::ZERO;
        let mut previous_vat = 0;
        if let Some(input_lines) = body.get("lines") {
            let input_lines = if input_lines.is_null() {
                &[][..]
            } else {
                input_lines
                    .as_array()
                    .ok_or_else(Error::validation)?
                    .as_slice()
            };
            for (index, line) in input_lines.iter().enumerate() {
                fields(line, &["item", "quantity", "discount", "vat"])?;
                let existing = old_lines.get(index);
                // New lines display the previous product; explicitly clearing it still ends entry.
                let default_item = existing
                    .or_else(|| stored_lines.last())
                    .map(|record| text(record, "il_product"))
                    .unwrap_or("");
                let shown_item = string(line, "item", default_item, 13)?;
                let item = shown_item.to_ascii_uppercase();
                if item.is_empty() {
                    break;
                }
                let stock = store::rows(connection, stock_lookup_sql(&item), &[&item])?
                    .pop()
                    .ok_or_else(|| Error::refusal("ITEM_NOT_ON_FILE", "Not on File"))?;
                let qty = integer(line, "quantity", number(&stock, "stock_held"), 5)?;
                if invoice.is_some() {
                    if existing.is_some_and(|record| text(record, "il_product") != item) {
                        return Err(Error::refusal("ITEM_NOT_ON_FILE", "Not on File"));
                    }
                    let old = old_lines
                        .get(index)
                        .map(|r| number(r, "il_qty"))
                        .unwrap_or(0);
                    return Err(Error::refusal("AMEND_QUANTITY_LOOP", &format!("{old:05}")));
                }
                if qty == 0 {
                    return Err(Error::refusal("ZERO_QUANTITY", ""));
                }
                if qty > number(&stock, "stock_held") {
                    return Err(Error::refusal(
                        "QUANTITY_ABOVE_STOCK_HELD",
                        &format!("{:05}", number(&stock, "stock_held")),
                    ));
                }
                let unit = amount(&stock, "stock_retail");
                let base = unit * Decimal::from(qty);
                if base >= dec("10000000") {
                    return Err(Error::refusal("SizEr", "SizEr"));
                }
                let discount =
                    input_money(line, "discount", amount(&account, "sales_discount"), 2)?;
                let discount_value = (base * discount / Decimal::from(100))
                    .round_dp_with_strategy(2, RoundingStrategy::ToZero);
                let line_net = base - discount_value;
                let vat_code = integer(line, "vat", previous_vat, 1)?;
                if vat_code > 3 {
                    return Err(Error::refusal("VAT_CODE_REJECTED", &vat_code.to_string()));
                }
                previous_vat = vat_code;
                let rate = if vat_code == 0 {
                    Decimal::ZERO
                } else {
                    amount(&sys, &format!("vat_rate_{vat_code}"))
                };
                let line_vat = rounded(line_net * rate / Decimal::from(100));
                let description = text(&stock, "stock_desc");
                priced.push(json!({"item":shown_item,"description":description,"quantity":qty,"unitPrice":money(unit),"discount":format!("{discount:05.2}"),"vat":vat_code}));
                let rec = json!({"il_invoice":invoice_no,"il_letter":"","il_line":index+1,"il_product":item,"il_pa":format!("{}{}",text(&stock,"stock_sa_first"),text(&stock,"stock_sa_second")),"il_qty":qty as i16,"il_type":typ.to_string(),"il_description":description,"il_net":money(line_net),"il_unit":money(unit),"il_discount":money(discount),"il_vat":money(line_vat),"il_vat_code":vat_code,"il_update":""});
                stored_lines.push(rec.as_object().unwrap().clone());
                total_net += line_net;
                total_vat += line_vat;
            }
        } else if invoice.is_some() {
            stored_lines = old_lines;
            total_net = amount(&record, "ih_net");
            total_vat = amount(&record, "ih_vat");
            for line in &stored_lines {
                priced.push(json!({"item":text(line,"il_product"),"description":text(line,"il_description"),"quantity":number(line,"il_qty"),"unitPrice":text(line,"il_unit"),"discount":format!("{:05.2}",amount(line,"il_discount")),"vat":number(line,"il_vat_code")}));
            }
        }
        if stored_lines.is_empty() {
            return Err(Error::refusal("NO_LINES", ""));
        }
        let days = if typ == 2 {
            integer(body, "days", number(&account, "sales_credit"), 2)?
        } else if typ == 4 {
            number(&sys, "pf_retention")
        } else {
            0
        };
        let carriage = input_money(body, "carriage", Decimal::ZERO, 7)?;
        let computed_carriage_vat =
            rounded(carriage * amount(&sys, "vat_rate_1") / Decimal::from(100))
                % Decimal::from(1000000);
        let carriage_vat = input_money(body, "carriageVat", computed_carriage_vat, 6)?;
        let late = typ == 2 && number(&account, "sales_late") == 1;
        let late_charge_display = if late {
            input_money(
                body,
                "lateCharge",
                (total_net / Decimal::from(10))
                    .max(Decimal::from(4))
                    .round_dp_with_strategy(2, RoundingStrategy::ToZero),
                7,
            )?
        } else {
            Decimal::ZERO
        };
        let late_charge = late_charge_display % Decimal::from(1000);
        let late_days = if late {
            integer(body, "lateChargeDays", days, 2)?
        } else {
            0
        };
        put(&mut record, "ih_invoice", invoice_no);
        put(&mut record, "ih_type", typ);
        put(&mut record, "ih_date", invoice_date);
        put(&mut record, "ih_nos", &code[..6.min(code.len())]);
        put(
            &mut record,
            "ih_check",
            code.chars()
                .nth(6)
                .and_then(|c| c.to_digit(10))
                .unwrap_or(0),
        );
        for (field, column) in [("reference", "ih_ref"), ("order", "ih_order")] {
            let value = string(body, field, text(&record, column), 10)?;
            put(&mut record, column, value);
        }
        for (key, value) in [
            ("ih_net", total_net),
            ("ih_vat", total_vat),
            ("ih_carriage", carriage),
            ("ih_c_vat", carriage_vat),
            ("ih_deduct_amt", late_charge),
            ("ih_deduct_vat", Decimal::ZERO),
            ("ih_p_c", Decimal::ZERO),
            ("ih_extra", Decimal::ZERO),
            ("ih_e_vat", Decimal::ZERO),
            ("ih_discount", Decimal::ZERO),
        ] {
            put(&mut record, key, money(value));
        }
        put(&mut record, "ih_lines", stored_lines.len());
        put(&mut record, "ih_days", days);
        put(&mut record, "ih_deduct_days", late_days);
        put(&mut record, "ih_status", "P");
        store::insert(connection, "invoice_header", &record)?;
        for line in &stored_lines {
            store::insert(connection, "invoice_line", line)?;
            if invoice.is_none() {
                let item = text(line, "il_product");
                let mut stock = one(connection, stock_lookup_sql(item), &[&item])?;
                let qty = number(line, "il_qty");
                let cost = amount(&stock, "stock_cost");
                let mut held = number(&stock, "stock_held") - if typ == 4 { 0 } else { qty };
                if held < 0 {
                    let presales = number(&stock, "stock_pre_sales") - held;
                    put(&mut stock, "stock_pre_sales", presales);
                    held = 0;
                }
                put(&mut stock, "stock_held", held);
                put(&mut stock, "stock_value", money(Decimal::from(held) * cost));
                store::insert(connection, "stockctl", &stock)?;
                let ordinal = connection.query_row(
                    "SELECT COALESCE(MAX(ordinal),0)+1 FROM staudit",
                    [],
                    |r| r.get::<_, i64>(0),
                )?;
                let audit = json!({"ordinal":ordinal,"audit_type":3,"audit_invoice_po":invoice_no,"audit_cr_for_invoice":0,"audit_stock_key":item,"audit_desc":text(line,"il_description"),"audit_process_date":date(number(&record,"ih_date")).format("%d/%m/%Y").to_string(),"audit_reverse_transaction":0,"audit_transaction_qty":qty,"audit_unit_cost":"0.0000","audit_stock_value_change":money(if typ==4{Decimal::ZERO}else{-Decimal::from(qty)*cost}),"audit_no":number(&sys,"stk_audit_no")});
                store::insert(connection, "staudit", audit.as_object().unwrap())?;
                put(&mut sys, "stk_activity_rep_run", 0);
            }
        }
        if invoice.is_none() {
            put(&mut sys, "next_invoice", invoice_no + 1);
        }
        put(&mut sys, "s_flag_i", 1);
        put(&mut sys, "file_status__19", 1);
        store::insert(connection, "system", &sys)?;
        let result = json!({"invoice":invoice_no,"customer":shown_customer,"type":kind(&record),"lines":priced,"warnings":warnings,"net":money(total_net),"vat":money(total_vat),"gross":money(total_net+total_vat),"days":days,"carriage":money(carriage),"carriageVat":money(if late{carriage_vat}else{computed_carriage_vat}),"lateCharge":if late{json!(money(late_charge_display))}else{Value::Null},"lateChargeDays":if late{json!(days)}else{Value::Null},"totalNet":if late{json!(money(net(&record)))}else{Value::Null},"totalVat":if late{json!(money(vat(&record)))}else{Value::Null},"total":if late{json!(money(net(&record)+vat(&record)))}else{Value::Null}});
        Ok(result)
    })();
    if !result
        .as_ref()
        .is_err_and(|error| error.code == "STORE_ERROR")
    {
        stores.finish()?;
    }
    result
}
fn report_totals(proof: bool) -> Value {
    let mut totals = json!({});
    for typ in ["Receipts", "Invoices", "Credit Notes"] {
        totals[typ] = if proof {
            json!({"goods":"0.00","discount":"0.00","promptPay":"0.00","carriage":"0.00","net":"0.00","vat":"0.00","gross":"0.00"})
        } else {
            json!({"net":"0.00","vat":"0.00","gross":"0.00"})
        };
    }
    if !proof {
        totals["lateDeductions"] = json!("0.00");
    }
    totals
}
fn total_add(totals: &mut Value, typ: &str, key: &str, value: Decimal) {
    let old = dec(totals[typ][key].as_str().unwrap_or("0"));
    totals[typ][key] = json!(money(old + value));
}
/// Produce the unposted invoice proof without changing the invoice print file.
pub fn proof(data: &Path) -> Result<Value> {
    let stores = Stores::open(
        data,
        &[
            ("system", true),
            ("invoice", false),
            ("salesled", false),
            ("analysis", false),
        ],
    )?;
    let connection = &stores.connection;
    let sys = system(connection)?;
    if number(&sys, "file_status__16") == 0
        && store::rows(connection, "SELECT * FROM invoice_header LIMIT 1", &[])?.is_empty()
    {
        return Err(Error::refusal(
            "SL120",
            "SL120 No Transactions to proof! ...Press return for menu.",
        ));
    }
    let mut totals = report_totals(true);
    let mut entries = vec![];
    let mut vats = vec![];
    let mut missing_customers = false;
    for code in 1..=3 {
        vats.push(json!({"code":code,"rate":text(&sys,&format!("vat_rate_{code}")),"receipts":"0.00","invoices":"0.00","creditNotes":"0.00"}));
    }
    for record in store::rows(
        connection,
        "SELECT * FROM invoice_header WHERE ih_status!='Z' AND ih_type!=4 ORDER BY ih_invoice,ih_letter",
        &[],
    )? {
        let account = store::rows(
            connection,
            "SELECT * FROM salesled WHERE sales_key=?",
            &[&customer(&record)],
        )?
        .pop();
        missing_customers |= account.is_none();
        let name = account
            .as_ref()
            .map(|account| text(account, "sales_name"))
            .unwrap_or("!! Customer Unknown");
        let typ = number(&record, "ih_type");
        let label = if typ == 1 { "Receipts" } else { "Invoices" };
        let vat_field = if typ == 1 { "receipts" } else { "invoices" };
        let additional = amount(&record, "ih_c_vat") + amount(&record, "ih_e_vat");
        let current = dec(vats[0][vat_field].as_str().unwrap_or("0"));
        vats[0][vat_field] = json!(money(current + additional));
        let mut analysis = vec![];
        for line in lines(connection, number(&record, "ih_invoice"))? {
            analysis.push(json!({"code":text(&line,"il_pa"),"value":text(&line,"il_net"),"vat":number(&line,"il_vat_code")}));
            let code = number(&line, "il_vat_code");
            if (1..=3).contains(&code) {
                let field = if typ == 1 { "receipts" } else { "invoices" };
                let old = dec(vats[code as usize - 1][field].as_str().unwrap_or("0"));
                vats[code as usize - 1][field] = json!(money(old + amount(&line, "il_vat")));
            }
        }
        let mut entry = json!({"number":number(&record,"ih_invoice"),"date":date(number(&record,"ih_date")).to_string(),"customer":customer(&record),"name":name,"type":if typ==1{"Receipt"}else{"Invoice"},"goods":text(&record,"ih_net"),"net":money(net(&record)),"vat":money(vat(&record)),"gross":money(net(&record)+vat(&record)),"analysis":analysis});
        entry["name"] = json!(name.chars().take(25).collect::<String>().trim_end());
        if amount(&record, "ih_deduct_amt") != Decimal::ZERO {
            entry["lateCharge"] = json!(text(&record, "ih_deduct_amt"));
        }
        entries.push(entry);
        for (key, value) in [
            ("goods", amount(&record, "ih_net")),
            ("discount", amount(&record, "ih_extra")),
            ("promptPay", amount(&record, "ih_deduct_amt")),
            ("carriage", amount(&record, "ih_carriage")),
            ("net", net(&record)),
            ("vat", vat(&record)),
            ("gross", net(&record) + vat(&record)),
        ] {
            total_add(&mut totals, label, key, value);
        }
    }
    connection.execute("UPDATE system SET run_date=run_date", [])?;
    let mut result = json!({"entries":entries,"totals":totals,"vat":vats});
    let pending = data.join("proof-print.tmp");
    std::fs::write(
        &pending,
        proof_report(connection, &sys, &result, missing_customers)?,
    )?;
    for entry in result["entries"].as_array_mut().into_iter().flatten() {
        if let Some(analysis) = entry["analysis"].as_array_mut() {
            analysis.truncate(1);
        }
    }
    stores.finish()?;
    std::fs::rename(pending, data.join("prt-1"))?;
    Ok(result)
}
fn sales_value(
    connection: &rusqlite::Connection,
    first: &str,
    second: &str,
) -> Result<Record> {
    if let Some(record) = store::rows(
        connection,
        "SELECT * FROM value WHERE va_system='S' AND va_first=? AND va_second=?",
        &[&first, &second],
    )?
    .pop()
    {
        return Ok(record);
    }
    let mut analysis = store::rows(
        connection,
        "SELECT * FROM analysis WHERE pa_system='S' AND pa_first=? AND pa_second=?",
        &[&first, &second],
    )?
    .pop();
    if analysis.is_none() {
        // sl055 creates emergency analysis metadata rather than refusing the invoice.
        let record = json!({"pa_system":"S","pa_first":first,"pa_second":second,"pa_gl":0,"pa_desc":"Emergency Name","pa_print":""});
        store::insert(connection, "analysis", record.as_object().unwrap())?;
        if !second.is_empty() {
            connection.execute(
                "INSERT OR IGNORE INTO analysis (pa_system,pa_first,pa_second,pa_gl,pa_desc,pa_print) VALUES ('S',?,'',0,'Emergency Name','')",
                [&first],
            )?;
        }
        analysis = Some(record.as_object().unwrap().clone());
    }
    let analysis = analysis.unwrap();
    let mut record = blank(connection, "value")?;
    for field in ["system", "first", "second", "gl", "desc", "print"] {
        put(&mut record, &format!("va_{field}"), analysis[&format!("pa_{field}")].clone());
    }
    for field in ["va_v_this", "va_v_last", "va_v_year"] {
        put(&mut record, field, "0.00");
    }
    if !second.is_empty()
        && !store::rows(
            connection,
            "SELECT * FROM analysis WHERE pa_system='S' AND pa_first=? AND pa_second=''",
            &[&first],
        )?
        .is_empty()
    {
        let group = sales_value(connection, first, "")?;
        store::insert(connection, "value", &group)?;
    }
    Ok(record)
}
fn value_add(
    connection: &rusqlite::Connection,
    code: &str,
    value: Decimal,
    count: i64,
) -> Result<bool> {
    let first = code.get(..1).unwrap_or("").trim_end();
    let second = code.get(1..).unwrap_or("").trim_end();
    let mut records = vec![sales_value(connection, first, second)?];
    // A blank second code is already the group record: count it only once.
    if !second.is_empty() {
        records.extend(store::rows(
            connection,
            "SELECT * FROM value WHERE va_system='S' AND va_first=? AND va_second=''",
            &[&first],
        )?);
    }
    let group_updated = records.len() > 1;
    for mut record in records {
        for field in ["va_v_this", "va_v_year"] {
            add(&mut record, field, value);
        }
        for field in ["va_t_this", "va_t_year"] {
            let total = number(&record, field) + count;
            put(&mut record, field, total);
        }
        store::insert(connection, "value", &record)?;
    }
    Ok(group_updated)
}
/// Perform both posting stages inside one multi-store transaction.
pub fn post(data: &Path, body: &Value) -> Result<Value> {
    fields(body, &["confirm"])?;
    let confirm = string(body, "confirm", "YES", 3)?.to_ascii_uppercase();
    let stores = Stores::open(
        data,
        &[
            ("system", true),
            ("invoice", true),
            ("salesled", true),
            ("openitm2", true),
            ("openitm3", true),
            ("analysis", true),
            ("value", true),
            ("batch", true),
            ("posting", true),
        ],
    )?;
    let connection = &stores.connection;
    let mut sys = system(connection)?;
    defaults(connection)?;
    let records = store::rows(
        connection,
        "SELECT * FROM invoice_header WHERE ih_type!=4 ORDER BY ih_invoice,ih_letter",
        &[],
    )?;
    let unprinted = records
        .iter()
        .any(|r| text(r, "ih_status") == "P" || text(r, "ih_status_l") != "L");
    let mut specials_done = false;
    for mut record in records {
        if text(&record, "ih_status") == "P" || text(&record, "ih_status_l") != "L" {
            continue;
        }
        let typ = number(&record, "ih_type");
        for (code, value) in [
            (if typ == 1 { "vp" } else { "vo" }, vat(&record)),
            ("zc", amount(&record, "ih_carriage")),
            ("zd", amount(&record, "ih_deduct_amt")),
        ] {
            if !specials_done && value != Decimal::ZERO {
                value_add(connection, code, value, 1)?;
            }
        }
        specials_done = true;
        for mut line in lines(connection, number(&record, "ih_invoice"))? {
            if text(&line, "il_update") != "Z" {
                // sl055 reaches the line marker only after updating a parent group.
                if value_add(connection, text(&line, "il_pa"), amount(&line, "il_net"), 1)? {
                    put(&mut line, "il_update", "Z");
                    store::insert(connection, "invoice_line", &line)?;
                }
            }
        }
        // sl055 revisits unanalysed lines even when their header is already applied.
        if text(&record, "ih_status") == "Z" {
            continue;
        }
        let mut oi = blank(connection, "openitm2")?;
        for field in [
            "nos",
            "check",
            "invoice",
            "date",
            "p_c",
            "net",
            "extra",
            "carriage",
            "vat",
            "discount",
            "e_vat",
            "c_vat",
            "type",
            "deduct_amt",
            "deduct_vat",
            "deduct_days",
        ] {
            put(
                &mut oi,
                &format!("oi_{field}"),
                record[&format!("ih_{field}")].clone(),
            );
        }
        put(&mut oi, "oi_paid", "0.00");
        put(&mut oi, "oi_description", text(&record, "ih_order"));
        let ordinal =
            connection.query_row("SELECT COALESCE(MAX(ordinal),0)+1 FROM openitm2", [], |r| {
                r.get::<_, i64>(0)
            })?;
        put(&mut oi, "ordinal", ordinal);
        store::insert(connection, "openitm2", &oi)?;
        put(&mut record, "ih_status", "Z");
        put(&mut record, "ih_status_a", "A");
        store::insert(connection, "invoice_header", &record)?;
        if typ == 2 {
            let mut fourth = one(connection, "SELECT * FROM system_4 WHERE slot=4", &[])?;
            add(
                &mut fourth,
                "sl_invoices_this_month",
                net(&record) + vat(&record),
            );
            store::insert(connection, "system_4", &fourth)?;
        }
    }
    put(&mut sys, "file_status__18", 1);
    if confirm != "YES" {
        store::insert(connection, "system", &sys)?;
        stores.finish()?;
        if unprinted {
            return Err(Error::refusal(
                "SL122",
                "SL122 Unprinted Invoices Exist. Correct & Run Again / SL002 Note error and hit return",
            ));
        }
        return Ok(json!({"messages":[],"posting":null}));
    }
    let mut records = vec![];
    for queued in store::rows(connection, "SELECT * FROM openitm2 ORDER BY ordinal", &[])? {
        records.push(header(connection, number(&queued, "oi_invoice"))?);
    }
    let mut entries = vec![];
    let mut totals = report_totals(false);
    let mut batch = blank(connection, "batch")?;
    let batch_no = number(&sys, "next_batch");
    let mut slot = number(&sys, "postings") + 1;
    for (key, value) in [
        ("ledger", json!(3)),
        ("batch_nos", json!(batch_no)),
        ("batch_start", json!(slot)),
        ("bcycle", json!(number(&sys, "cyclea"))),
        ("entered", json!(number(&sys, "run_date"))),
        ("description", json!("Sales Ledger Invoices")),
        ("convention", json!("CR")),
        ("batch_def_code", json!("SL")),
        ("batch_def_vat", json!("O")),
    ] {
        put(&mut batch, key, value);
    }
    for field in ["input_gross", "input_vat", "actual_gross", "actual_vat"] {
        put(&mut batch, field, "0.00");
    }
    connection.execute("DELETE FROM openitm2", [])?;
    let mut missing_customers = false;
    for mut record in records {
        if text(&record, "ih_status") == "P" || text(&record, "ih_status_l") != "L" {
            continue;
        }
        let typ = number(&record, "ih_type");
        let invoice = number(&record, "ih_invoice");
        let account = store::rows(
            connection,
            "SELECT * FROM salesled WHERE sales_key=?",
            &[&customer(&record)],
        )?
        .pop();
        let mut account = if let Some(account) = account {
            account
        } else {
            missing_customers = true;
            let mut account = blank(connection, "salesled")?;
            for field in [
                "sales_discount",
                "sales_current",
                "sales_last",
                "sales_unapplied",
                "turnover_q1",
                "turnover_q2",
                "turnover_q3",
                "turnover_q4",
            ] {
                put(&mut account, field, "0.00");
            }
            put(&mut account, "sales_key", customer(&record));
            put(&mut account, "sales_name", "*** Customer Unknown ***");
            account
        };
        let old = amount(&account, "sales_current") - amount(&account, "sales_unapplied");
        let goods = amount(&record, "ih_net") + amount(&record, "ih_extra");
        let activity = number(&account, "sales_activety");
        let average = (Decimal::from(activity * number(&account, "sales_average")) + goods)
            / Decimal::from(activity + 1);
        put(&mut account, "sales_activety", activity + 1);
        put(&mut account, "sales_average", average.to_i64().unwrap_or(0));
        let quarter = number(&sys, "current_quarter");
        if (1..=4).contains(&quarter) {
            add(&mut account, &format!("turnover_q{quarter}"), goods);
        } else {
            add(&mut account, "sales_last", goods);
        }
        put(&mut account, "sales_last_inv", number(&record, "ih_date"));
        if typ == 1 {
            put(&mut account, "sales_last_pay", number(&record, "ih_date"));
        } else {
            add(&mut account, "sales_current", net(&record) + vat(&record));
        }
        if number(&account, "sales_status") == 0 {
            put(&mut account, "sales_status", 1);
        }
        let new = amount(&account, "sales_current") - amount(&account, "sales_unapplied");
        store::insert(connection, "salesled", &account)?;
        let mut oi = blank(connection, "openitm3")?;
        for field in [
            "nos",
            "check",
            "invoice",
            "date",
            "p_c",
            "net",
            "extra",
            "carriage",
            "vat",
            "discount",
            "e_vat",
            "c_vat",
            "type",
            "deduct_amt",
            "deduct_vat",
            "deduct_days",
        ] {
            put(
                &mut oi,
                &format!("oi_{field}"),
                record
                    .get(&format!("ih_{field}"))
                    .cloned()
                    .unwrap_or(json!(0)),
            );
        }
        put(&mut oi, "oi_description", text(&record, "ih_order"));
        put(&mut oi, "oi_paid", "0.00");
        store::insert(connection, "openitm3", &oi)?;
        put(&mut record, "ih_status", "Z");
        put(&mut record, "ih_status_a", "A");
        store::insert(connection, "invoice_header", &record)?;
        let count = number(&batch, "items") + 1;
        put(&mut batch, "items", count);
        for field in ["input_gross", "actual_gross"] {
            add(&mut batch, field, net(&record));
        }
        for field in ["input_vat", "actual_vat"] {
            add(&mut batch, field, vat(&record));
        }
        let posting = json!({"slot":slot,"batch":batch_no,"post_number":count,"post_code":"SL","post_date":date(number(&record,"ih_date")).format("%d/%m/%y").to_string(),"post_dr":number(&sys,"s_debtors"),"post_cr":number(&sys,"sl_sales_ac"),"post_amount":money(net(&record)),"post_legend":format!("{invoice} : {}",text(&account,"sales_name")),"dr_pc":0,"cr_pc":0,"vat_pc":0,"vat_ac":number(&sys,"vat_ac"),"vat_amount":money(vat(&record)),"post_vat_side":"CR"});
        store::insert(connection, "posting", posting.as_object().unwrap())?;
        slot += 1;
        entries.push(json!({"number":invoice,"date":date(number(&record,"ih_date")).to_string(),"customer":customer(&record),"name":text(&account,"sales_name"),"type":if typ==1{"Receipt"}else{"Invoice"},"oldBalance":money(old),"newBalance":money(new),"deduction":null,"net":money(net(&record)),"vat":money(vat(&record)),"gross":money(net(&record)+vat(&record))}));
        entries.last_mut().unwrap()["name"] = json!(
            text(&account, "sales_name")
                .chars()
                .take(25)
                .collect::<String>()
                .trim_end()
        );
        for (key, value) in [
            ("net", net(&record)),
            ("vat", vat(&record)),
            ("gross", net(&record) + vat(&record)),
        ] {
            total_add(
                &mut totals,
                if typ == 1 { "Receipts" } else { "Invoices" },
                key,
                value,
            );
        }
    }
    store::insert(connection, "batch", &batch)?;
    put(&mut sys, "next_batch", batch_no + 1);
    put(&mut sys, "postings", slot);
    put(&mut sys, "s_flag_a", 1);
    put(&mut sys, "s_flag_i", 2);
    put(&mut sys, "oi_3_flag", "Y");
    put(&mut sys, "file_status__19", 1);
    put(&mut sys, "file_status__18", 0);
    store::insert(connection, "system", &sys)?;
    let mut posting = json!({"entries":entries,"totals":totals});
    finish_with_print(
        stores,
        data,
        "prt-1",
        &posting_report_body(&sys, &posting),
        &posting_report(&sys, &posting, missing_customers),
    )?;
    // The legacy answer omits CR-suffixed balance rows, but the printed report keeps them.
    posting["entries"].as_array_mut().unwrap().retain(|entry| {
        let entry = entry.as_object().unwrap();
        amount(entry, "oldBalance") >= Decimal::ZERO && amount(entry, "newBalance") >= Decimal::ZERO
    });
    Ok(
        json!({"messages":if unprinted{vec!["SL122 Unprinted Invoices Exist. Correct & Run Again","SL002 Note error and hit return"]}else{vec![]},"posting":posting}),
    )
}
fn report_row(cells: &[(usize, usize, String)]) -> String {
    let mut line = vec![b' '; 132];
    for (offset, width, value) in cells {
        cell(&mut line, *offset, *width, value);
    }
    String::from_utf8(line).unwrap()
}
fn report_line(output: &mut String, line: &str, advance: usize) {
    output.push_str(&"\n".repeat(advance));
    output.push_str(&format!("{line:132}"));
}
fn cr(raw: &Value, width: usize) -> String {
    let value = dec(raw.as_str().unwrap_or("0"));
    format!(
        "{:>number_width$}{}",
        money(value.abs()),
        if value < Decimal::ZERO { "CR" } else { "  " },
        number_width = width - 2
    )
}
fn report_header(output: &mut String, sys: &Record, proof: bool) {
    report_line(
        output,
        &report_row(&[
            (
                0,
                if proof { 49 } else { 54 },
                if proof {
                    "SL050 (3.01.10)".into()
                } else {
                    "SL060 (3.01.14)".into()
                },
            ),
            (
                if proof { 49 } else { 54 },
                70,
                if proof {
                    "Unapplied Sales Transaction Report".into()
                } else {
                    "Invoice Posting Report".into()
                },
            ),
            (124, 8, "Page   1".into()),
        ]),
        if proof { 1 } else { 0 },
    );
    report_line(
        output,
        &report_row(&[
            (0, 54, text(sys, "usera").into()),
            (
                122,
                10,
                date(number(sys, "run_date")).format("%d/%m/%Y").to_string(),
            ),
        ]),
        1,
    );
    report_line(
        output,
        if proof {
            "  Number ---Date--- <------------Customer------------>  --Type--           Goods                 <---Net-->  <---Vat-->  <--Gross-> "
        } else {
            " Number     Date    <------------Customer------------>   Type    Old Balance  New Balance   Dedn     Net         Vat       Gross    "
        },
        2,
    );
    report_line(output, "", 1);
}
fn proof_report(
    connection: &rusqlite::Connection,
    sys: &Record,
    result: &Value,
    missing_customers: bool,
) -> Result<String> {
    let mut output = String::new();
    report_header(&mut output, sys, true);
    for entry in result["entries"].as_array().into_iter().flatten() {
        let invoice = entry["number"].as_i64().unwrap_or(0);
        let parsed = NaiveDate::parse_from_str(entry["date"].as_str().unwrap_or(""), "%Y-%m-%d")
            .unwrap_or(date(number(sys, "run_date")));
        report_line(
            &mut output,
            &report_row(&[
                (0, 9, format!("{invoice:8} ")),
                (9, 11, parsed.format("%d/%m/%Y ").to_string()),
                (20, 8, entry["customer"].as_str().unwrap_or("").into()),
                (28, 25, entry["name"].as_str().unwrap_or("").into()),
                (58, 14, entry["type"].as_str().unwrap_or("").into()),
                (72, 12, cr(&entry["goods"], 12)),
                (97, 12, cr(&entry["net"], 12)),
                (109, 12, cr(&entry["vat"], 12)),
                (121, 12, cr(&entry["gross"], 12)),
            ]),
            2,
        );
        for (index, analysis) in entry["analysis"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            report_line(
                &mut output,
                &report_row(&[
                    (
                        46,
                        12,
                        if index == 0 {
                            "Analysis".into()
                        } else {
                            "".into()
                        },
                    ),
                    (58, 6, analysis["code"].as_str().unwrap_or("").into()),
                    (
                        64,
                        8,
                        if index == 0 {
                            "Value".into()
                        } else {
                            "".into()
                        },
                    ),
                    (72, 12, cr(&analysis["value"], 12)),
                    (
                        86,
                        9,
                        if index == 0 {
                            "Vat Code".into()
                        } else {
                            "".into()
                        },
                    ),
                    (95, 1, analysis["vat"].to_string()),
                ]),
                1,
            );
        }
        if !entry["lateCharge"].is_null() {
            report_line(
                &mut output,
                &report_row(&[
                    (46, 12, "Late Charge".into()),
                    (72, 12, cr(&entry["lateCharge"], 12)),
                ]),
                1,
            );
        }
        let record = header(connection, invoice)?;
        if amount(&record, "ih_carriage") != Decimal::ZERO {
            report_line(
                &mut output,
                &report_row(&[
                    (46, 12, "Carriage".into()),
                    (72, 12, cr(&record["ih_carriage"], 12)),
                    (
                        95,
                        1,
                        if amount(&record, "ih_c_vat") == Decimal::ZERO {
                            "0".into()
                        } else {
                            "1".into()
                        },
                    ),
                ]),
                1,
            );
        }
    }
    report_line(&mut output, "", 3);
    report_line(
        &mut output,
        "                                    Goods    Discount  Prompt Pay    Carriage         Net         Vat       Gross",
        2,
    );
    report_line(&mut output, "", 1);
    for typ in ["Receipts", "Invoices", "Credit Notes"] {
        let totals = &result["totals"][typ];
        let mut cells = vec![(7, 6, "Total".into()), (13, 18, typ.into())];
        for (index, key) in [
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
            cells.push((31 + 12 * index, 12, cr(&totals[key], 12)));
        }
        report_line(&mut output, &report_row(&cells), 1);
    }
    if missing_customers {
        report_line(&mut output, "Warning Record/s Missing In Sales File", 2);
    }
    report_line(
        &mut output,
        "V.A.T. Reconciliation       Receipts       Invoices   Credit Notes",
        2,
    );
    report_line(&mut output, "", 1);
    for vat in result["vat"].as_array().into_iter().flatten() {
        report_line(
            &mut output,
            &report_row(&[
                (0, 9, "Vat Code".into()),
                (9, 1, vat["code"].to_string()),
                (
                    13,
                    5,
                    format!("{:5.2}", dec(vat["rate"].as_str().unwrap_or("0"))),
                ),
                (18, 5, "%".into()),
                (23, 13, cr(&vat["receipts"], 13)),
                (36, 15, cr(&vat["invoices"], 15)),
                (51, 15, cr(&vat["creditNotes"], 15)),
            ]),
            1,
        );
    }
    output.push('\n');
    Ok(output)
}
fn posting_report_body(sys: &Record, result: &Value) -> String {
    let mut output = String::new();
    report_header(&mut output, sys, false);
    for entry in result["entries"].as_array().into_iter().flatten() {
        let invoice = entry["number"].as_i64().unwrap_or(0);
        let parsed = NaiveDate::parse_from_str(entry["date"].as_str().unwrap_or(""), "%Y-%m-%d")
            .unwrap_or(date(number(sys, "run_date")));
        report_line(
            &mut output,
            &report_row(&[
                (0, 9, format!("{invoice:8} ")),
                (9, 11, parsed.format("%d/%m/%Y ").to_string()),
                (20, 9, entry["customer"].as_str().unwrap_or("").into()),
                (29, 25, entry["name"].as_str().unwrap_or("").into()),
                (56, 9, entry["type"].as_str().unwrap_or("").into()),
                (65, 12, cr(&entry["oldBalance"], 12)),
                (77, 12, cr(&entry["newBalance"], 12)),
                (96, 12, cr(&entry["net"], 12)),
                (108, 12, cr(&entry["vat"], 12)),
                (120, 12, cr(&entry["gross"], 12)),
            ]),
            1,
        );
    }
    output
}
fn posting_report(sys: &Record, result: &Value, missing_customers: bool) -> String {
    let mut output = posting_report_body(sys, result);
    for (index, typ) in ["Receipts", "Invoices", "Credit Notes"].iter().enumerate() {
        let totals = &result["totals"][typ];
        report_line(
            &mut output,
            &report_row(&[
                (11, 14, "Total  Posted".into()),
                (25, 18, (*typ).into()),
                (43, 13, cr(&totals["net"], 13)),
                (56, 13, cr(&totals["vat"], 13)),
                (69, 13, cr(&totals["gross"], 13)),
            ]),
            if index == 0 { 3 } else { 2 },
        );
    }
    report_line(
        &mut output,
        &report_row(&[
            (0, 43, "           Total  Amount Late Deductions".into()),
            (43, 13, cr(&result["totals"]["lateDeductions"], 13)),
        ]),
        2,
    );
    report_line(
        &mut output,
        "                        Un-Applied Credits C/F",
        3,
    );
    if missing_customers {
        report_line(
            &mut output,
            "SL134 Warning Record/s missing in Sales File",
            3,
        );
    }
    output.push('\n');
    output
}
fn print_line(output: &mut String, line: &str, advance: usize) {
    output.push_str(&"\n".repeat(advance));
    output.push_str(&format!("{line:102}"));
}
fn cell(line: &mut [u8], offset: usize, width: usize, value: &str) {
    let bytes = value.as_bytes();
    let count = width
        .min(bytes.len())
        .min(line.len().saturating_sub(offset));
    line[offset..offset + count].copy_from_slice(&bytes[..count]);
}
fn row(cells: &[(usize, usize, String)]) -> String {
    let mut line = vec![b' '; 102];
    for (offset, width, value) in cells {
        cell(&mut line, *offset, *width, value);
    }
    String::from_utf8(line).unwrap()
}
fn printed_amount(value: Decimal, width: usize) -> String {
    if value == Decimal::ZERO {
        " ".repeat(width)
    } else {
        format!("{:>width$}", money(value))
    }
}
/// Print pending invoices after validating all stores needed by the run.
pub fn print(data: &Path) -> Result<Value> {
    let stores = Stores::open(
        data,
        &[
            ("system", true),
            ("invoice", true),
            ("salesled", false),
            ("delivery", false),
            ("analysis", false),
        ],
    )?;
    let connection = &stores.connection;
    let mut sys = system(connection)?;
    let mut output = String::new();
    let mut results = vec![];
    let mut discount_heading = true;
    // A failed legacy read retains the preceding customer buffer, initially NUL-filled.
    let mut account = Record::new();
    put(&mut account, "sales_name", "\0".repeat(30));
    put(&mut account, "sales_addr1", "\0".repeat(96));
    for mut record in store::rows(
        connection,
        "SELECT * FROM invoice_header WHERE ih_status='P' ORDER BY ih_invoice,ih_letter",
        &[],
    )? {
        let invoice = number(&record, "ih_invoice");
        if let Some(found) = store::rows(
            connection,
            "SELECT * FROM salesled WHERE sales_key=?",
            &[&customer(&record)],
        )?
        .pop()
        {
            account = found;
        }
        let detail = lines(connection, invoice)?;
        let delivery = if number(&account, "delivery_tag") > 0 {
            store::rows(
                connection,
                "SELECT * FROM delivery WHERE deliv_key_type='D' AND deliv_purchase_key=?",
                &[&customer(&record)],
            )?
            .pop()
        } else {
            None
        };
        let title = match number(&record, "ih_type") {
            1 => "Receipt",
            4 => "Pro-Forma",
            _ => "Invoice",
        };
        if !output.is_empty() {
            output.push('\x0c');
            output.push_str(&" ".repeat(102));
        }
        print_line(&mut output, &format!("  {title}"), 4);
        print_line(&mut output, &format!("  {}", "=".repeat(title.len())), 1);
        print_line(
            &mut output,
            if number(&record, "ih_type") == 4 {
                "                                     This is not a VAT Invoice"
            } else {
                ""
            },
            2,
        );
        let clock = Utc::now().format("%H:%M").to_string();
        print_line(
            &mut output,
            &format!(
                "                         INVOICE                         Page 1 of 1 {} {clock}",
                date(number(&record, "ih_date")).format("%d/%m/%Y")
            ),
            1,
        );
        print_line(
            &mut output,
            &format!(
                "                                                                        Inv: {invoice:8}"
            ),
            2,
        );
        print_line(
            &mut output,
            &row(&[
                (0, 31, text(&account, "sales_name").into()),
                (
                    35,
                    30,
                    delivery
                        .as_ref()
                        .map(|record| text(record, "deliv_name"))
                        .unwrap_or("")
                        .into(),
                ),
            ]),
            1,
        );
        let delimiter = text(&sys, "sl_delim");
        // UNSTRING reads the two padded PIC X(48) fields as one address group.
        let address = format!(
            "{:48}{:48}",
            text(&account, "sales_addr1"),
            text(&account, "sales_addr2")
        );
        let parts = address
            .split(if delimiter.is_empty() {
                "\\"
            } else {
                delimiter
            })
            .collect::<Vec<_>>();
        let delivery_address = delivery
            .as_ref()
            .map(|record| {
                format!(
                    "{:48}{:48}",
                    text(record, "deliv_addr1"),
                    text(record, "deliv_addr2")
                )
            })
            .unwrap_or_default();
        let delivery_parts = delivery_address
            .split(if delimiter.is_empty() {
                "\\"
            } else {
                delimiter
            })
            .collect::<Vec<_>>();
        for index in 0..5 {
            let value = parts.get(index).copied().unwrap_or("");
            let mut cells = vec![
                (0, 31, value.to_string()),
                (
                    35,
                    30,
                    delivery_parts.get(index).copied().unwrap_or("").to_string(),
                ),
            ];
            if index == 1 {
                cells.push((70, 7, "Order:".into()));
                cells.push((77, 11, text(&record, "ih_order").into()));
            }
            if index == 2 {
                cells.push((70, 7, " Ref :".into()));
                cells.push((77, 11, text(&record, "ih_ref").into()));
            }
            if index == 3 {
                cells.push((70, 7, " A/C :".into()));
                cells.push((77, 7, customer(&record)));
            }
            print_line(&mut output, &row(&cells), 1);
        }
        print_line(&mut output, "", 2);
        print_line(
            &mut output,
            if discount_heading {
                "Product Code  Item Description                 Qty      Cost  Disc       Net       Vat"
            } else {
                "Product Code  Item Description                 Qty      Cost             Net       Vat"
            },
            1,
        );
        let mut visible = vec![];
        for line in &detail {
            let discount = amount(line, "il_discount");
            discount_heading = discount != Decimal::ZERO;
            let printed = row(&[
                (0, 13, text(line, "il_product").into()),
                (14, 30, text(line, "il_description").into()),
                (44, 6, format!("{:6}", number(line, "il_qty"))),
                (50, 10, printed_amount(amount(line, "il_unit"), 10)),
                (60, 6, printed_amount(discount, 6)),
                (
                    66,
                    1,
                    if discount != Decimal::ZERO {
                        "%".into()
                    } else {
                        " ".into()
                    },
                ),
                (67, 10, printed_amount(amount(line, "il_net"), 10)),
                (77, 10, printed_amount(amount(line, "il_vat"), 10)),
            ]);
            print_line(&mut output, &printed, 1);
            if discount == Decimal::ZERO && amount(line, "il_vat") != Decimal::ZERO {
                visible.push(json!({"item":text(line,"il_product"),"description":text(line,"il_description"),"quantity":number(line,"il_qty"),"unitPrice":text(line,"il_unit"),"discount":null,"net":text(line,"il_net"),"vat":text(line,"il_vat")}));
                visible.last_mut().unwrap()["description"] = json!(
                    text(line, "il_description")
                        .chars()
                        .take(30)
                        .collect::<String>()
                        .trim_end()
                );
            }
        }
        let summary = |description: &str, terms: &str, days: i64, net: Decimal, vat: Decimal| {
            row(&[
                (0, 14, terms.into()),
                (
                    14,
                    3,
                    if days == 0 {
                        "   ".into()
                    } else {
                        format!("{days:3}")
                    },
                ),
                (41, 24, description.into()),
                (65, 11, printed_amount(net, 11)),
                (76, 11, printed_amount(vat, 11)),
            ])
        };
        print_line(
            &mut output,
            &summary(
                "",
                "Credit Terms: ",
                number(&record, "ih_days"),
                amount(&record, "ih_net"),
                amount(&record, "ih_vat"),
            ),
            27_usize.saturating_sub(detail.len()),
        );
        print_line(
            &mut output,
            &summary(
                if amount(&record, "ih_deduct_amt") != Decimal::ZERO {
                    "Late Payment Surcharge"
                } else {
                    ""
                },
                "",
                0,
                amount(&record, "ih_deduct_amt"),
                Decimal::ZERO,
            ),
            1,
        );
        print_line(&mut output, "", 1);
        print_line(
            &mut output,
            &summary(
                "",
                "",
                0,
                amount(&record, "ih_carriage"),
                amount(&record, "ih_c_vat"),
            ),
            2,
        );
        let prompt_pay = number(&account, "sales_credit") != 0
            && amount(&record, "ih_deduct_amt") != Decimal::ZERO;
        print_line(
            &mut output,
            &row(&[
                (
                    14,
                    16,
                    if prompt_pay {
                        "Prompt pay time:".into()
                    } else {
                        "".into()
                    },
                ),
                (
                    30,
                    3,
                    if prompt_pay && number(&record, "ih_deduct_days") != 0 {
                        format!("{:3}", number(&record, "ih_deduct_days"))
                    } else {
                        "".into()
                    },
                ),
            ]),
            1,
        );
        print_line(
            &mut output,
            &row(&[
                (13, 7, printed_amount(amount(&record, "ih_deduct_amt"), 7)),
                (65, 11, printed_amount(net(&record), 11)),
                (76, 11, printed_amount(vat(&record), 11)),
            ]),
            1,
        );
        print_line(
            &mut output,
            &row(&[
                (65, 11, "Total Due: ".into()),
                (
                    76,
                    11,
                    format!("{:>11}", money(net(&record) + vat(&record))),
                ),
            ]),
            2,
        );
        print_line(&mut output, "", 5);
        results.push(json!({"invoice":invoice,"lines":visible,"order":text(&record,"ih_order"),"reference":text(&record,"ih_ref"),"account":customer(&record),"totalDue":money(net(&record)+vat(&record))}));
        put(&mut record, "ih_status", "I");
        put(&mut record, "ih_status_l", "L");
        store::insert(connection, "invoice_header", &record)?;
    }
    if !output.is_empty() {
        output.push('\n');
    }
    put(&mut sys, "first_sl_inv", 0);
    store::insert(connection, "system", &sys)?;
    finish_with_print(
        stores,
        data,
        "prt-2",
        output.strip_suffix('\n').unwrap_or(&output),
        &output,
    )?;
    Ok(json!({"invoices":results}))
}

// Legacy flushes report bodies before updating the stores, and closes the report
// afterwards. Keep that crash-visible body, but restore the old file on refusal.
pub(crate) fn finish_with_print(
    stores: Stores,
    data: &Path,
    name: &str,
    body: &str,
    completed: &str,
) -> Result<()> {
    let destination = data.join(name);
    let preview = data.join(format!("{name}.body.tmp"));
    let pending = data.join(format!("{name}.complete.tmp"));
    let backup = data.join(format!("{name}.previous.tmp"));
    std::fs::write(&preview, body)?;
    std::fs::write(&pending, completed)?;
    let previous = match std::fs::rename(&destination, &backup) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };
    if let Err(error) = std::fs::rename(&preview, &destination) {
        if previous {
            std::fs::rename(&backup, &destination)?;
        }
        return Err(error.into());
    }
    if let Err(error) = stores.finish() {
        if previous {
            std::fs::rename(&backup, &destination)?;
        } else {
            std::fs::remove_file(&destination)?;
        }
        return Err(error);
    }
    std::fs::rename(&pending, &destination)?;
    if previous {
        let _ = std::fs::remove_file(backup);
    }
    Ok(())
}
