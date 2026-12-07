//! Cash entry, appropriation, proof and posting (sl080, sl090, sl095, sl100).
use crate::{
    cash_print, invoice_print,
    invoices::money,
    runtime::{self, AppState, Error, Record, Result, integer, text},
    stock::{date_number, display_day, iso_day, number, trunc},
};
use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::HeaderMap,
};
use rusqlite::{Connection, types::Value as SqlValue};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use std::sync::Arc;

/// Store a signed seven-digit monetary receiving field.
pub fn put(row: &mut Record, field: &str, value: Decimal) {
    row.insert(
        field.into(),
        json!(money(trunc(value, 2) % Decimal::from(10_000_000))),
    );
}
/// Combine the open item's customer number and check digit.
pub fn key(row: &Record) -> String {
    format!("{}{}", text(row, "oi_nos"), integer(row, "oi_check"))
}
/// Include goods, taxes, carriage and any outstanding prompt-payment charge.
pub fn total(row: &Record) -> Decimal {
    [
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
    .map(|f| number(row, f))
    .sum()
}
/// Read the open-item store in a program-selected, internal sort order.
pub fn items(c: &Connection, order: &str) -> Result<Vec<Record>> {
    runtime::rows(
        c,
        &format!("SELECT * FROM openitm3.openitm3 ORDER BY {order}"),
        &[],
    )
}
/// Replace an open item using its complete composite key within the caller's transaction.
pub fn save_item(c: &Connection, row: &Record) -> Result<()> {
    c.execute(
        "DELETE FROM openitm3.openitm3 WHERE oi_nos=? AND oi_check=? AND oi_invoice=?",
        rusqlite::params![
            text(row, "oi_nos"),
            integer(row, "oi_check"),
            integer(row, "oi_invoice")
        ],
    )?;
    runtime::save(c, "openitm3.openitm3", row, true, "oi_invoice")
}
/// Read a customer without treating an absent account as a store failure.
pub fn customer(c: &Connection, code: &str) -> Result<Record> {
    runtime::one(
        c,
        "SELECT * FROM salesled.salesled WHERE sales_key=?",
        &[SqlValue::Text(code.into())],
    )?
    .ok_or_else(|| Error::refusal("CUSTOMER_NOT_FOUND", ""))
}
/// Require the sales open-item file's created flag.
pub fn ready(s: &Record) -> Result<()> {
    if integer(s, "file_status__19") != 1 {
        return Err(message(19));
    }
    Ok(())
}
/// Preserve the sales menu's transaction-state refusals and continuation prompt.
pub fn message(n: i64) -> Error {
    let msg = match n {
        11 => "T-011 **Payments Not Proofed**",
        19 => "T-019 **Sales Transactions Not Posted**",
        24 => "T-024 **Payments Not Posted**",
        28 => "T-028 Invoices Not Posted; Payment Entry Not Allowed",
        _ => "T-030 **No Payments To Correct/Proof/Post**",
    };
    Error::refusal(
        &format!("T-{n:03}"),
        &format!("{msg} / S-015 Press Return To Continue"),
    )
}
fn numeric(v: &Value) -> Result<Decimal> {
    let raw = v
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string());
    let parts: Vec<_> = raw.split('.').collect();
    if parts.len() > 2
        || parts[0].is_empty()
        || parts[0].len() > 7
        || !parts[0].bytes().all(|b| b.is_ascii_digit())
        || parts
            .get(1)
            .is_some_and(|s| s.is_empty() || s.len() > 2 || !s.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(Error::validation("Invalid payment amount"));
    }
    raw.parse()
        .map_err(|_| Error::validation("Invalid payment amount"))
}
fn validate(input: &Record) -> Result<()> {
    for (field, v) in input {
        match field.as_str() {
            "customer" => {
                if !v.as_str().is_some_and(|s| runtime::ascii(s, 7)) {
                    return Err(Error::validation("Invalid customer"));
                }
            }
            "date" => {
                let s = v.as_str().unwrap_or("");
                if s.len() != 10
                    || s.as_bytes()[4] != b'-'
                    || s.as_bytes()[7] != b'-'
                    || !s
                        .bytes()
                        .enumerate()
                        .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
                {
                    return Err(Error::validation("Invalid date"));
                }
            }
            "amount" => {
                numeric(v)?;
            }
            "allocations" => {
                for a in v
                    .as_array()
                    .ok_or_else(|| Error::validation("Invalid allocations"))?
                {
                    numeric(a)?;
                }
            }
            "takeDeduction" | "useUnapplied" => {
                if !v.is_boolean() {
                    return Err(Error::validation("Expected boolean"));
                }
            }
            _ => return Err(Error::validation("Unknown payment field")),
        }
    }
    if !input.contains_key("customer") || !input.contains_key("amount") {
        return Err(Error::validation("customer and amount are required"));
    }
    Ok(())
}
/// Enter one payment, reserving its invoice allocations until cash posting.
pub async fn enter(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    validate(&input)?;
    state.sales(&headers,|c,s|{
        if integer(s,"s_flag_i")==1{return Err(message(28));}ready(s)?;
        runtime::attach(c,&state.data,"salesled",true)?;runtime::attach(c,&state.data,"openitm3",true)?;
        let answer=runtime::atomic(c,||{
            let date=if input.contains_key("date"){date_number(text(&input,"date")).ok_or_else(||Error::refusal("INVALID_DATE",""))?}else{integer(s,"run_date")};
            let mut cust=customer(c,&text(&input,"customer").to_ascii_uppercase())?;
            let amount=number(&input,"amount"); if amount.is_zero(){return Err(Error::refusal("ZERO_PAYMENT",""));}
            let unapplied=input.get("useUnapplied").and_then(Value::as_bool).unwrap_or(false)&&!number(&cust,"sales_unapplied").is_zero();
            if unapplied && amount>number(&cust,"sales_unapplied"){return Err(Error::refusal("PAYMENT_TOO_HIGH",""));}
            if unapplied {let new=number(&cust,"sales_unapplied")-amount;put(&mut cust,"sales_unapplied",new);runtime::save(c,"salesled.salesled",&cust,false,"sales_key")?;}
            let batch=integer(s,"first_sl_batch").max(1);let mut allocated=Decimal::ZERO;let mut deductions=Decimal::ZERO;let mut displayed=Vec::new();let mut last_clear=0;
            let allocations=input.get("allocations").and_then(Value::as_array);let mut allocation_index=0;
            for mut oi in items(c,"oi_nos,oi_check,oi_invoice")? {
                if key(&oi)!=text(&cust,"sales_key") || integer(&oi,"oi_type")!=2 || integer(&oi,"oi_b_nos")!=0 {continue;}
                last_clear=integer(&oi,"oi_date_cleared");
                let gross=total(&oi);let already=number(&oi,"oi_paid");
                if gross==already && integer(&oi,"oi_status")==0 {oi.insert("oi_status".into(),json!(1));oi.insert("oi_date_cleared".into(),json!(date));save_item(c,&oi)?;continue;}
                if gross<=already{continue;}
                let ded=number(&oi,"oi_deduct_amt")+number(&oi,"oi_deduct_vat");
                let within=integer(&oi,"oi_date")+integer(&oi,"oi_deduct_days")+1>date;
                let outstanding=gross-already-if within{ded}else{Decimal::ZERO};
                let offered=if outstanding>amount{amount-allocated}else{outstanding};
                let paid=allocations.and_then(|a|a.get(allocation_index)).map(numeric).transpose()?.unwrap_or(offered);
                allocation_index+=1;
                displayed.push(json!({"invoice":integer(&oi,"oi_invoice"),"date":iso_day(integer(&oi,"oi_date")),"outstanding":money(outstanding),"deductible":money(if within{ded}else{Decimal::ZERO}),"paid":money(paid),"note":if outstanding.is_zero(){json!("Fully Paid")}else{Value::Null}}));
                if !paid.is_zero(){
                    if allocated+paid>amount || paid>gross-already{return Err(Error::refusal("PAYMENT_TOO_HIGH","Payment Too High"));}
                    allocated+=paid;
                    let take=(within&&paid==outstanding)||(!within&&paid==outstanding-ded&&input.get("takeDeduction").and_then(Value::as_bool).unwrap_or(true));
                    if take {put(&mut oi,"oi_deduct_amt",Decimal::ZERO);put(&mut oi,"oi_deduct_vat",Decimal::ZERO);deductions+=ded;}
                    if take||paid==outstanding||already+paid==total(&oi){oi.insert("oi_status".into(),json!(1));oi.insert("oi_date_cleared".into(),json!(date));last_clear=date;}
                    put(&mut oi,"oi_paid",already+paid);let pc=number(&oi,"oi_p_c")+paid;put(&mut oi,"oi_p_c",pc);
                    oi.insert("oi_cr".into(),json!((paid*Decimal::from(100)).normalize().to_string().parse::<i64>().unwrap_or(0)));
                    oi.insert("oi_b_nos".into(),json!(batch));oi.insert("oi_b_item".into(),json!(1));save_item(c,&oi)?;
                }
                if allocated>=amount{break;}
            }
            let code=text(&cust,"sales_key");
            let mut payment=json!({"oi_nos":&code[..6],"oi_check":code[6..].parse::<i64>().unwrap_or(0),"oi_invoice":batch*1000+1,"oi_date":date,"oi_b_nos":batch,"oi_b_item":1,"oi_type":if unapplied{6}else{5},"oi_description":"","oi_hold_flag":"","oi_unapl":"","oi_p_c":"0.00","oi_net":money(allocated),"oi_extra":"0.00","oi_carriage":"0.00","oi_vat":"0.00","oi_discount":"0.00","oi_e_vat":"0.00","oi_c_vat":"0.00","oi_paid":money(amount),"oi_status":0,"oi_deduct_days":0,"oi_deduct_amt":money(deductions),"oi_deduct_vat":"0.00","oi_days":0,"oi_cr":0,"oi_applied":"","oi_date_cleared":last_clear}).as_object().cloned().unwrap();
            // The payment header inherits the last invoice's cleared date in sl080's shared buffer.
            put(&mut payment,"oi_deduct_amt",deductions%Decimal::from(1000));
            runtime::save(c,"openitm3.openitm3",&payment,true,"oi_invoice")?;
            c.execute("UPDATE system SET first_sl_batch=?1,oi_3_flag='Y',s_flag_p=?2 WHERE slot=1",rusqlite::params![(batch+1)%100000,if unapplied{integer(s,"s_flag_p")}else{1}])?;
            Ok(json!({"batch":format!("{batch}/001"),"customer":text(&input,"customer"),"balanceBefore":money(number(&cust,"sales_current")),"batchTotal":if unapplied{Value::Null}else{json!(money(amount))},"appropriations":displayed}))
        });
        if answer.as_ref().err().is_some_and(|error|matches!(error.code.as_str(),"ZERO_PAYMENT"|"CUSTOMER_NOT_FOUND"|"INVALID_DATE")) {
            c.execute("UPDATE system SET first_sl_batch=(first_sl_batch+1)%100000,oi_3_flag='Y' WHERE slot=1",[])?;
        }
        answer
    }).map(Json)
}
/// Proof every pending payment in batch order, retaining the exact printer report.
pub async fn proof(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    if !runtime::body(body)?.is_empty() {
        return Err(Error::validation("payment proof takes no inputs"));
    }
    state.sales(&headers,|c,s|{
        if integer(s,"s_flag_p")==0{return Err(message(30));}
        runtime::attach(c,&state.data,"openitm3",false)?;runtime::attach(c,&state.data,"salesled",false)?;
        let mut sorted=items(c,"oi_b_nos,oi_b_item,oi_type DESC,oi_date,oi_invoice")?;
        sorted.retain(|r|!matches!(integer(r,"oi_type"),1|3)&&(integer(r,"oi_b_nos")!=0||integer(r,"oi_b_item")!=0));
        let mut payments:Vec<Value>=Vec::new();let mut sums=[[Decimal::ZERO;3];2];let mut saved=String::new();let mut sav_approp=Decimal::ZERO;
        for oi in sorted {
            let typ=integer(&oi,"oi_type");
            if matches!(typ,5|6)&&integer(&oi,"oi_status")==0 {
                saved=key(&oi);sav_approp=number(&oi,"oi_net");let cust=customer(c,&saved)?;let index=usize::from(typ==6);
                for (index2,col) in ["oi_paid","oi_net","oi_deduct_amt"].iter().enumerate(){sums[index][index2]+=number(&oi,col);}
                // Blank appropriation fields prevent the legacy print parser recognizing the payment.
                if sav_approp!=Decimal::ZERO {
                    payments.push(json!({"batch":format!("{}/{:03}",integer(&oi,"oi_b_nos"),integer(&oi,"oi_b_item")),"type":if typ==6{"J"}else{"P"},"date":iso_day(integer(&oi,"oi_date")),"customer":saved,"name":text(&cust,"sales_name").chars().take(29).collect::<String>(),"value":money(number(&oi,"oi_paid")%Decimal::from(1_000_000)),"appropriated":money(sav_approp),"deduction":if number(&oi,"oi_deduct_amt").is_zero(){Value::Null}else{json!(money(number(&oi,"oi_deduct_amt")))},"appropriations":[]}));
                }
            }else if typ==2 && key(&oi)==saved && !number(&oi,"oi_paid").is_zero() && total(&oi)!=number(&oi,"oi_paid") && let Some(p)=payments.last_mut(){
                p["appropriations"].as_array_mut().unwrap().push(json!({"invoice":integer(&oi,"oi_invoice"),"date":iso_day(integer(&oi,"oi_date")),"appropriated":money(number(&oi,"oi_paid").min(sav_approp)),"balance":if total(&oi)==number(&oi,"oi_paid"){Value::Null}else{json!(money(total(&oi)-number(&oi,"oi_paid")))}}));
            }
        }
        let totals=proof_totals(sums);let answer=json!({"payments":payments,"totals":totals});
        let bytes=cash_print::proof(c,s,&answer)?;
        runtime::atomic(c,||{c.execute("UPDATE system SET s_flag_p=2,oi_3_flag='Y' WHERE slot=1",[])?;Ok(())})?;
        invoice_print::write(&state.data,"prt-1",&bytes)?;Ok(answer)
    }).map(Json)
}
fn proof_totals(sums: [[Decimal; 3]; 2]) -> Value {
    let mut result = Record::new();
    for (name, s) in ["payments", "journals"].iter().zip(sums) {
        result.insert((*name).into(),json!({"Payments":money(s[0]),"Appropriations":money(s[1]),"Unapplied Cash":money(s[0]-s[1]),"Deductions Taken":money(s[2])}));
    }
    json!(result)
}
/// Post proofed cash and customer statistics in one multi-store transaction.
pub async fn post(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    for (f, v) in &input {
        if f != "confirm" || !v.as_str().is_some_and(|s| runtime::ascii(s, 3)) {
            return Err(Error::validation("Invalid posting confirmation"));
        }
    }
    state
        .sales(&headers, |c, s| {
            if integer(s, "s_flag_p") != 2 {
                return Err(message(11));
            }
            if input
                .get("confirm")
                .is_some_and(|v| !v.as_str().unwrap_or("").eq_ignore_ascii_case("YES"))
            {
                return Err(Error::refusal("NOTHING_PRINTED", ""));
            }
            for name in ["openitm3", "salesled"] {
                runtime::attach(c, &state.data, name, true)?;
            }
            if integer(s, "level_1") == 1 {
                for name in ["batch", "posting"] {
                    runtime::attach(c, &state.data, name, true)?;
                }
            }
            let needs_value = items(c, "oi_nos,oi_check,oi_invoice")?.iter().any(|r| {
                matches!(integer(r, "oi_type"), 5 | 6)
                    && integer(r, "oi_status") == 0
                    && !number(r, "oi_deduct_amt").is_zero()
            });
            if needs_value {
                runtime::attach(c, &state.data, "value", true)?;
            }
            let mut answer = runtime::atomic(c, || post_run(c, s, needs_value))?;
            invoice_print::write(&state.data, "prt-1", &cash_print::posting(s, &answer))?;
            answer["entries"].as_array_mut().unwrap().retain(|entry| {
                entry["type"] == "Payment"
                    && [
                        "oldBalance",
                        "newBalance",
                        "payment",
                        "deduction",
                        "apportioned",
                    ]
                    .iter()
                    .all(|field| !cash_print::dec(&entry[field]).is_sign_negative())
            });
            Ok(answer)
        })
        .map(Json)
}
fn post_run(c: &Connection, s: &Record, needs_value: bool) -> Result<Value> {
    let mut sums = [[Decimal::ZERO; 3]; 2];
    let mut entries = Vec::new();
    let mut posted = Vec::new();
    let mut last_customer: Option<Record> = None;
    let mut deductions_count = 0;
    for mut oi in items(c, "oi_nos,oi_check,oi_invoice")? {
        let typ = integer(&oi, "oi_type");
        if typ == 2 && integer(&oi, "oi_b_nos") != 0 && integer(&oi, "oi_b_item") != 0 {
            // sl100 computes statistics on the previous sales buffer, before reading this payment's customer.
            if integer(&oi, "oi_date_cleared") != 0
                && let Some(cust) = last_customer.as_mut()
            {
                let days = integer(&oi, "oi_date_cleared") - integer(&oi, "oi_date");
                let activity = integer(cust, "sales_pay_activety");
                let avg = (activity * integer(cust, "sales_pay_average") + days) / (activity + 1);
                cust.insert("sales_pay_activety".into(), json!(activity + 1));
                cust.insert("sales_pay_average".into(), json!(avg));
                cust.insert(
                    "sales_pay_worst".into(),
                    json!(days.max(integer(cust, "sales_pay_worst"))),
                );
            }
            oi.insert("oi_b_nos".into(), json!(0));
            oi.insert("oi_b_item".into(), json!(0));
            oi.insert("oi_cr".into(), json!(0));
            save_item(c, &oi)?;
            continue;
        }
        if !matches!(typ, 5 | 6)
            || integer(&oi, "oi_status") != 0
            || (integer(&oi, "oi_b_nos") == 0 && integer(&oi, "oi_b_item") == 0)
        {
            continue;
        }
        let mut cust = customer(c, &key(&oi))?;
        let old = number(&cust, "sales_current") - number(&cust, "sales_unapplied");
        let paid = number(&oi, "oi_paid");
        let approp = number(&oi, "oi_net");
        let deduction = number(&oi, "oi_deduct_amt");
        let mut current = number(&cust, "sales_current") - approp - deduction;
        let mut unapplied = number(&cust, "sales_unapplied") + paid - approp;
        if current.is_sign_negative() {
            unapplied -= current;
            current = Decimal::ZERO;
        }
        put(&mut cust, "sales_current", current);
        put(&mut cust, "sales_unapplied", unapplied);
        cust.insert("sales_last_pay".into(), oi["oi_date"].clone());
        runtime::save(c, "salesled.salesled", &cust, false, "sales_key")?;
        if !deduction.is_zero() {
            deductions_count += 1;
        }
        let index = usize::from(typ == 6);
        sums[index][0] += paid;
        sums[index][1] += deduction;
        sums[index][2] += approp;
        entries.push(json!({"batch":format!("{}/{:03}",integer(&oi,"oi_b_nos"),integer(&oi,"oi_b_item")),"date":iso_day(integer(&oi,"oi_date")),"customer":key(&oi),"name":text(&cust,"sales_name").chars().take(25).collect::<String>(),"type":if typ==6{"Cr Journal"}else{"Payment"},"oldBalance":money(old),"newBalance":money(current-unapplied),"payment":money(paid),"deduction":money(deduction),"apportioned":money(approp)}));
        put(&mut oi, "oi_paid", approp);
        oi.insert("oi_status".into(), json!(1));
        save_item(c, &oi)?;
        posted.push((oi, cust.clone()));
        last_customer = Some(cust);
    }
    let mut sys4 = runtime::one(c, "SELECT * FROM system_4 WHERE slot=4", &[])?
        .ok_or_else(|| Error::store("Missing system totals"))?;
    let payments = number(&sys4, "sl_payments") + sums[0][0];
    put(&mut sys4, "sl_payments", payments);
    runtime::save(c, "system_4", &sys4, false, "slot")?;
    if needs_value {
        for second in ["d", ""] {
            if let Some(mut row) = runtime::one(
                c,
                "SELECT * FROM value.value WHERE va_system='S' AND va_first='z' AND va_second=?",
                &[SqlValue::Text(second.into())],
            )? {
                for f in ["va_t_this", "va_t_year"] {
                    row.insert(
                        f.into(),
                        json!((integer(&row, f) - deductions_count).abs() % 100000),
                    );
                }
                for f in ["va_v_this", "va_v_year"] {
                    let val = number(&row, f) - sums[0][1] - sums[1][1];
                    put(&mut row, f, val);
                }
                c.execute(
                    "DELETE FROM value.value WHERE va_system='S' AND va_first='z' AND va_second=?",
                    [second],
                )?;
                runtime::save(c, "value.value", &row, true, "va_system")?;
            }
        }
    }
    if integer(s, "level_1") == 1 {
        let batch = integer(s, "next_batch");
        let start = integer(s, "postings") + 1;
        let mut sum = Decimal::ZERO;
        for (index, (oi, cust)) in posted.iter().enumerate() {
            let date = display_day(integer(oi, "oi_date"));
            let app = number(oi, "oi_paid");
            sum += app;
            let row=json!({"slot":start+index as i64,"batch":batch,"post_number":index+1,"post_code":"SL","post_date":format!("{}{}",&date[..6],&date[8..]),"post_dr":integer(s,"sl_pay_ac"),"dr_pc":0,"post_cr":integer(s,"s_debtors"),"cr_pc":0,"post_amount":money(app),"post_legend":format!("{:05}/{:03}  :  {}",integer(oi,"oi_b_nos"),integer(oi,"oi_b_item"),text(cust,"sales_name")).chars().take(32).collect::<String>(),"vat_ac":0,"vat_pc":0,"post_vat_side":"CR","vat_amount":"0.00"}).as_object().cloned().unwrap();
            runtime::save(c, "posting.posting", &row, true, "slot")?;
        }
        let row=json!({"ledger":3,"batch_nos":batch,"items":posted.len(),"batch_status":0,"cleared_status":0,"bcycle":integer(s,"cyclea"),"entered":integer(s,"run_date"),"proofed":0,"posted":0,"stored":0,"input_gross":money(sum),"input_vat":"0.00","actual_gross":money(sum),"actual_vat":"0.00","description":"Sales-Ledger Payments","bdefault":0,"convention":"CR","batch_def_ac":0,"batch_def_pc":0,"batch_def_code":"SL","batch_def_vat":"O","batch_start":start}).as_object().cloned().unwrap();
        runtime::save(c, "batch.batch", &row, true, "batch_nos")?;
        c.execute(
            "UPDATE system SET next_batch=next_batch+1,postings=? WHERE slot=1",
            [start + posted.len() as i64],
        )?;
    }
    c.execute(
        "UPDATE system SET s_flag_p=0,oi_3_flag='Y' WHERE slot=1",
        [],
    )?;
    let mut totals = Record::new();
    for (name, sum) in ["payments", "journals"].iter().zip(sums) {
        totals.insert(
            (*name).into(),
            json!({"payment":money(sum[0]%Decimal::from(1_000_000)),"deduction":money(sum[1]%Decimal::from(1_000_000)),"apportioned":money(sum[2]%Decimal::from(1_000_000))}),
        );
    }
    // The print parser does not recognize the legacy's two-word credit journal type.
    Ok(json!({"entries":entries,"totals":totals}))
}
