//! Statement production and fresh open-item aged-debtor analysis (sl110–sl120).
use crate::{
    cash,
    cash_print::{Printer, num, put},
    invoice_print,
    invoices::money,
    runtime::{self, AppState, Error, Record, Result, integer, text},
    stock::{display_day, iso_day, number, trunc},
};
use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::HeaderMap,
};
use rust_decimal::{Decimal, RoundingStrategy};
use serde_json::{Value, json};
use std::sync::Arc;

fn age(days: i64) -> usize {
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
fn age_json(values: [Decimal; 4]) -> Value {
    json!({"current":money(values[0]),"days30":money(values[1]),"days60":money(values[2]),"days90":money(values[3])})
}
fn comma(value: Decimal, places: usize) -> String {
    let raw = format!("{:.*}", places, value.abs());
    let mut parts = raw.split('.');
    let int = parts.next().unwrap_or("0");
    let mut out = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if let Some(frac) = parts.next() {
        out.push('.');
        out.push_str(frac);
    }
    out
}
fn grouped(row: &mut [u8], start: usize, width: usize, value: Decimal, places: usize, cr: bool) {
    let raw = format!(
        "{}{}",
        comma(value, places),
        if cr {
            if value.is_sign_negative() { "CR" } else { "  " }
        } else {
            ""
        }
    );
    put(row, start, width, &format!("{raw:>width$}"));
}
/// Print customer statements, retaining the legacy sort-file consumption semantics.
pub async fn statements(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    let input = runtime::body(body)?;
    for (field, value) in &input {
        let width = match field.as_str() {
            "account" => 7,
            "message1" | "message2" => 64,
            _ => return Err(Error::validation("Unknown statement input")),
        };
        if !value.as_str().is_some_and(|s| runtime::ascii(s, width)) {
            return Err(Error::validation("Invalid statement field"));
        }
    }
    state.sales(&headers,|c,s|{if integer(s,"file_status__19")!=1{c.execute("UPDATE system SET oi_3_flag='Y' WHERE slot=1",[])?;}cash::ready(s)?;runtime::attach(c,&state.data,"salesled",false)?;runtime::attach(c,&state.data,"openitm3",false)?;
        let sorted=if text(s,"oi_3_flag")=="N"&&!state.report_sort_available.load(std::sync::atomic::Ordering::Relaxed){Vec::new()}else{cash::items(c,"oi_nos,oi_check,oi_date,oi_invoice,oi_type")?};
        let selection=text(&input,"account").to_ascii_uppercase();let mut p=Printer::new();let mut statements=Vec::new();let mut index=0;
        for cust in runtime::rows(c,"SELECT * FROM salesled.salesled ORDER BY sales_key",&[])?{
            let code=text(&cust,"sales_key");if !selection.is_empty()&&!code.starts_with(selection.trim_end()){continue;}
            if number(&cust,"sales_current")-number(&cust,"sales_unapplied")==Decimal::ZERO{continue;}
            statement_header(&mut p,s,&cust);
            let mut balances=[Decimal::ZERO;4];let mut lines=0usize;let mut items=Vec::new();
            let unapplied=number(&cust,"sales_unapplied");if !unapplied.is_zero(){let mut row=p.blank();put(&mut row,13,11,&display_day(integer(s,"run_date")));put(&mut row,24,31,"Unapplied Credit Balance");num(&mut row,55,12,-unapplied,false,true);num(&mut row,78,13,-unapplied,false,true);p.after(&row,1);balances[0]-=unapplied;lines+=1;}
            while index<sorted.len()&&cash::key(&sorted[index]).as_str()<code{index+=1;}
            while index<sorted.len()&&cash::key(&sorted[index])==code{let oi=&sorted[index];index+=1;let typ=integer(oi,"oi_type");if matches!(typ,1|4){continue;}
                let gross=cash::total(oi);let paid=number(oi,"oi_paid");let (amount,out)=if typ==2{let out=gross-paid;(if out.is_zero()&&number(oi,"oi_p_c").is_zero(){gross}else{out+number(oi,"oi_p_c")},out)}else if typ==3{(gross,gross+paid)}else{(-paid,-paid+number(oi,"oi_net"))};
                balances[age(integer(s,"run_date")-integer(oi,"oi_date"))]+=out;
                let desc=if typ==2{if text(oi,"oi_description").is_empty(){"Goods".into()}else{format!("Goods As Per - {}",text(oi,"oi_description").split("  ").next().unwrap_or(""))}}else if typ==3{format!("Credit Note Re. Inv - {:>8}",integer(oi,"oi_cr"))}else if typ==6{"Unapplied Credit Allocated".into()}else{"Payment. Received With Thanks".into()};let desc:String=desc.chars().take(31).collect();
                lines+=1;if lines>28{p.string("",8);statement_header(&mut p,s,&cust);lines=1;}
                let mut row=p.blank();if !matches!(typ,5|6){put(&mut row,2,8,&format!("{:>8}",integer(oi,"oi_invoice")));put(&mut row,70,8,&format!("{:>8}",integer(oi,"oi_invoice")));items.push(json!({"number":integer(oi,"oi_invoice"),"date":iso_day(integer(oi,"oi_date")),"description":desc,"amount":money(amount),"remittance":money(out)}));}
                put(&mut row,13,11,&display_day(integer(oi,"oi_date")));put(&mut row,24,31,&desc);num(&mut row,55,12,amount,false,true);num(&mut row,78,13,out,false,true);p.after(&row,1);
            }
            let mut skip=32usize.saturating_sub(lines);if skip>=6{skip-=4;let mut row=p.blank();put(&mut row,1,64,text(&input,"message1"));p.after(&row,skip);let mut row=p.blank();put(&mut row,1,64,text(&input,"message2"));p.after(&row,1);skip=3;}
            let sum:Decimal=balances.iter().copied().sum();let mut row=p.blank();for (i,start) in [0,14,27,40].iter().enumerate(){num(&mut row,*start,12,balances[i],false,true);}num(&mut row,53,12,sum,false,true);num(&mut row,77,12,sum,false,true);p.after(&row,skip);p.string("",4);
            // Credit markers make the printed ageing row unreadable as six numeric fields.
            let mut result=Record::new();if balances.iter().all(|value| !value.is_sign_negative()) && !sum.is_sign_negative(){result.extend(age_json(balances).as_object().cloned().unwrap());result.insert("balance".into(),json!(money(sum)));result.insert("remittance".into(),json!(money(sum)));}result.insert("account".into(),json!(code));result.insert("date".into(),json!(iso_day(integer(s,"run_date"))));result.insert("items".into(),json!(items));statements.push(json!(result));
            if index>=sorted.len(){break;}
        }
        runtime::atomic(c,||{c.execute("UPDATE system SET oi_3_flag='N' WHERE slot=1",[])?;Ok(())})?;invoice_print::write(&state.data,"prt-2",&p.bytes)?;state.report_sort_available.store(false,std::sync::atomic::Ordering::Relaxed);Ok(json!({"statements":statements}))
    }).map(Json)
}
fn statement_header(p: &mut Printer, s: &Record, cust: &Record) {
    let mut row = p.blank();
    put(&mut row, 24, 32, text(s, "usera"));
    p.after(&row, 1);
    for (index, address) in ["address_1", "address_2", "address_3", "address_4"]
        .iter()
        .enumerate()
    {
        let mut row = p.blank();
        put(&mut row, 24, 24, text(s, address));
        put(
            &mut row,
            69,
            23,
            if index == 0 {
                text(s, "usera")
            } else {
                text(s, ["address_1", "address_2", "address_3"][index - 1])
            },
        );
        p.after(&row, 1);
    }
    let mut row = p.blank();
    put(&mut row, 9, 32, text(cust, "sales_name"));
    p.after(&row, 2);
    let address = format!(
        "{:<48}{:<48}",
        text(cust, "sales_addr1"),
        text(cust, "sales_addr2")
    );
    let delimiter = text(s, "sl_delim").chars().next().unwrap_or('\\');
    let parts: Vec<_> = address.split(delimiter).collect();
    for i in [0, 1, 2, 3, 4] {
        let mut row = p.blank();
        put(&mut row, 9, 32, parts.get(i).unwrap_or(&"").trim_end());
        if i == 0 {
            let date = display_day(integer(s, "run_date"));
            put(&mut row, 56, 10, &date);
            put(&mut row, 69, 10, &date);
            put(&mut row, 84, 7, text(cust, "sales_key"));
        }
        if i == 4 {
            put(&mut row, 59, 7, text(cust, "sales_key"));
        }
        p.after(&row, 1);
    }
    p.string("", 3);
}
fn aged_heading(p: &mut Printer, s: &Record, page: i64, stats: bool) {
    let mut row = p.blank();
    put(&mut row, 0, 56, "SL120 (3.01.07)");
    put(&mut row, 56, 68, "Aged Debtors Report");
    put(&mut row, 124, 5, "Page ");
    put(&mut row, 129, 3, &format!("{page:>3}"));
    if page == 1 {
        p.first = false;
        p.after(&row, 1);
    } else {
        p.page(&row);
        p.string("", 1);
    }
    let mut row = p.blank();
    put(&mut row, 0, 56, text(s, "usera"));
    put(
        &mut row,
        56,
        20,
        if stats {
            "Account Statistics"
        } else {
            "Current Period is "
        },
    );
    if !stats {
        put(&mut row, 74, 2, &format!("{:>2}", integer(s, "cyclea")));
    }
    put(&mut row, 122, 10, &display_day(integer(s, "run_date")));
    p.after(&row, if page == 1 { 2 } else { 1 });
    p.string(if stats{""}else{"Customer  Name                           Telephone     Invoice     Date       Current         30         60    90 & Over   Payments "},2);
}
/// Re-read open items on every aged-debtor run, never reuse the statement's consumed sort file.
pub async fn aged(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>> {
    if !runtime::body(body)?.is_empty() {
        return Err(Error::validation("aged debtors takes no inputs"));
    }
    state.sales(&headers,|c,s|{if integer(s,"file_status__19")!=1{c.execute("UPDATE system SET oi_3_flag='Y' WHERE slot=1",[])?;}cash::ready(s)?;if integer(s,"s_flag_p")==1{return Err(cash::message(24));}runtime::attach(c,&state.data,"salesled",false)?;runtime::attach(c,&state.data,"openitm3",false)?;
        let sorted=cash::items(c,"oi_nos,oi_check,oi_date,oi_invoice,oi_type")?;let customers=runtime::rows(c,"SELECT * FROM salesled.salesled ORDER BY sales_key",&[])?;
        let sys4=runtime::one(c,"SELECT * FROM system_4 WHERE slot=4",&[])?.ok_or_else(||Error::store("Missing system totals"))?;
        let mut p=Printer::new();let mut page=1;let mut count=0;aged_heading(&mut p,s,page,false);let mut result=Vec::<Value>::new();let mut counts=[0i64;4];let mut amounts=[Decimal::ZERO;4];let mut active=0;let mut unapp_count=0;let mut unapp=Decimal::ZERO;let mut credit_count=0;let mut credit=Decimal::ZERO;let mut late_count=0;let mut late=Decimal::ZERO;let mut pay_count=0;let mut sales_total=Decimal::ZERO;let mut last_read=String::new();let mut index=0;
        for cust in &customers {
            let current=number(cust,"sales_current")-number(cust,"sales_unapplied");sales_total+=current;
            if !number(cust,"sales_unapplied").is_zero()&&!number(cust,"sales_current").is_zero(){unapp_count+=1;unapp+=number(cust,"sales_unapplied");}
            if current.is_sign_negative(){credit_count+=1;credit+=current;}
            let last=integer(cust,"sales_last_inv").max(integer(cust,"sales_last_pay"));let code=text(cust,"sales_key");
            let is_active=if current.is_zero()&&integer(cust,"sales_last_pay")!=0&&integer(cust,"sales_last_pay")==integer(cust,"sales_last_inv"){last_read==code}else{!current.is_zero()||last>integer(s,"s_end_cycle_date")};
            if !is_active{continue;}active+=1;
            let mut first=true;let mut balances=[Decimal::ZERO;4];let mut bal_pay=Decimal::ZERO;let mut parsed_items=Vec::new();let mut parsed=false;
            let early_subtotal=!number(cust,"sales_unapplied").is_zero()&&last_read!=code;
            if !number(cust,"sales_unapplied").is_zero(){let mut row=p.blank();put(&mut row,0,9,code);put(&mut row,9,32,text(cust,"sales_name"));put(&mut row,41,13,text(cust,"sales_phone"));put(&mut row,54,20,"Unapplied Cash");num(&mut row,121,10,number(cust,"sales_unapplied"),false,false);p.after(&row,2);first=false;bal_pay+=number(cust,"sales_unapplied");count+=2;}
            if early_subtotal {aged_subtotal(&mut p,cust,current,balances,bal_pay);bal_pay=Decimal::ZERO;count+=2;}
            while index<sorted.len()&&cash::key(&sorted[index]).as_str()<code{let skipped=&sorted[index];let typ=integer(skipped,"oi_type");if matches!(typ,5|6){pay_count+=1;}
                if typ==5||(typ==6&&!number(skipped,"oi_deduct_amt").is_zero()){late_count+=1;late+=number(skipped,"oi_deduct_amt");}
                last_read=cash::key(skipped);index+=1;}
            while index<sorted.len()&&cash::key(&sorted[index])==code {
                let oi=&sorted[index];index+=1;last_read=if index<sorted.len(){cash::key(&sorted[index])}else{cash::key(oi)};let typ=integer(oi,"oi_type");if matches!(typ,1|4){continue;}
                if count>integer(s,"page_lines"){page+=1;aged_heading(&mut p,s,page,false);count=0;}
                let mut row=p.blank();if first{put(&mut row,0,9,code);put(&mut row,9,32,text(cust,"sales_name"));put(&mut row,41,13,text(cust,"sales_phone"));p.string("",1);count+=1;}
                let invoice=if matches!(typ,5|6){None}else{Some(integer(oi,"oi_invoice"))};if let Some(inv)=invoice{put(&mut row,54,8,&format!("{inv:>8}"));}put(&mut row,62,1,text(oi,"oi_hold_flag"));put(&mut row,64,10,&display_day(integer(oi,"oi_date")));
                let mut item=json!({"invoice":invoice,"date":iso_day(integer(oi,"oi_date")),"current":null,"days30":null,"days60":null,"days90":null,"payments":null});
                let out=cash::total(oi)-number(oi,"oi_paid");
                if typ==2{let bucket=if out.is_sign_negative(){0}else{age(integer(s,"run_date")-integer(oi,"oi_date"))};balances[bucket]+=out;amounts[bucket]+=out;if !out.is_zero(){counts[bucket]+=1;}let shown=if bucket==0&&out.is_zero(){number(oi,"oi_paid")}else{out};let (start,width)=match bucket{0=>(75,12),1=>(88,11),2=>(99,11),_=>(110,10)};num(&mut row,start,width,shown,false,bucket==0);if out.is_zero()&&bucket==0{put(&mut row,74,1,"<");put(&mut row,87,1,">");}
                if out==number(oi,"oi_deduct_amt")&&!out.is_zero(){put(&mut row,63,1,"L");}
                    // The driver's age slices overlap fixed-width fields; preserve its visible extraction.
                    item[["current","days30","days60","days90"][bucket]]=json!(money(shown));
                }else if matches!(typ,5|6){let paid=number(oi,"oi_paid");bal_pay+=paid;pay_count+=1;
                    if typ==5||!number(oi,"oi_deduct_amt").is_zero(){late_count+=1;late+=number(oi,"oi_deduct_amt");}
                    let shown=if paid==number(oi,"oi_net"){put(&mut row,120,1,"<");put(&mut row,131,1,">");paid}else{paid-number(oi,"oi_net")};num(&mut row,121,10,shown,false,false);item["payments"]=json!(money(shown));}
                if first&&invoice.is_some(){parsed=true;}
                if parsed{parsed_items.push(item);}first=false;p.after(&row,1);count+=1;
            }
            if !early_subtotal{aged_subtotal(&mut p,cust,current,balances,bal_pay);count+=2;}
            if parsed{let mut r=age_json(balances).as_object().cloned().unwrap();r.insert("customer".into(),json!(code));r.insert("name".into(),json!(text(cust,"sales_name").chars().take(31).collect::<String>()));r.insert("telephone".into(),if text(cust,"sales_phone").is_empty(){Value::Null}else{json!(text(cust,"sales_phone"))});r.insert("items".into(),json!(parsed_items));r.insert("terms".into(),json!(integer(cust,"sales_credit")));r.insert("creditLimit".into(),json!(integer(cust,"sales_limit").to_string()));r.insert("balance".into(),json!(money(current)));r.insert("payments".into(),json!(money(bal_pay)));result.push(json!(r));}
        }
        page+=1;aged_heading(&mut p,s,page,true);p.string("                             Total       Current         30           60       90 & Over",1);p.string("",1);let mut statistics=Record::new();
        let count_total:i64=counts.iter().sum();let sum:Decimal=amounts.iter().copied().sum();
        let count_values=[count_total,counts[0],counts[1],counts[2],counts[3]];let amount_values=[sum,amounts[0],amounts[1],amounts[2],amounts[3]];
        stat_counts(&mut p,"Number Of Invoices",&count_values,1);statistics.insert("Number Of Invoices".into(),json!(count_values.map(|n|n.to_string())));
        stat_money(&mut p,"Amount",&amount_values,1);statistics.insert("Amount".into(),json!(amount_values.map(money)));
        let mut percent=[Decimal::ZERO;5];percent[0]=Decimal::from(100);for i in 0..4{percent[i+1]=if sum.is_zero(){Decimal::ZERO}else{(amounts[i]*Decimal::from(100)/sum).round_dp_with_strategy(2,RoundingStrategy::MidpointAwayFromZero)};}stat_money(&mut p,"% of O/S Invoices",&percent,1);
        let mut average=[Decimal::ZERO;5];average[0]=if count_total==0{Decimal::from(100)}else{trunc(sum/Decimal::from(count_total),2)};for i in 0..4{if counts[i]!=0{average[i+1]=trunc(amounts[i]/Decimal::from(counts[i]),2);}}stat_money(&mut p,"Average O/S Amount",&average,1);
        p.string("                             Number       Amount",3);
        for (i,(label,n,value)) in [("Unapplied Cash",unapp_count,unapp),("Payments",pay_count,number(&sys4,"sl_payments")),("Credit Balances",credit_count,credit),("Late Charges",late_count,late)].iter().enumerate(){let mut row=p.blank();put(&mut row,0,25,label);put(&mut row,25,13,&format!("{:>8}",n));grouped(&mut row,38,13,*value,2,true);p.after(&row,if i==0{2}else{1});statistics.insert((*label).into(),json!([n.to_string(),money(*value)]));}
        for (label,n) in [("Number of Live Accounts",customers.len() as i64),("Number of Active Accounts",active)]{stat_counts(&mut p,label,&[n],1);statistics.insert(label.into(),json!([n.to_string()]));}
        let active_pct=if customers.is_empty(){Decimal::ZERO}else{trunc(Decimal::from(active*100)/Decimal::from(customers.len()),2)};stat_money(&mut p,"% Active",&[active_pct],1);statistics.insert("% Active".into(),json!([money(active_pct)]));
        p.string("  Reconciliation Data",3);p.string("",1);
        let brought=number(&sys4,"sl_os_bal_last_month");let invoices=number(&sys4,"sl_invoices_this_month");let credits=number(&sys4,"sl_credit_notes_this_month");let pays=number(&sys4,"sl_payments");let credit_ded=number(&sys4,"sl_credit_deductions");
        for (label,val) in [("Balance Brought Forward",brought),("Plus: Invoices Posted",invoices)]{stat_money(&mut p,label,&[val],1);statistics.insert(label.into(),json!([money(val)]));}p.string("                         --------------------------",1);stat_money_at(&mut p,"",brought+invoices,38,1);
        for (i,(label,key,val)) in [("Less: Credit Notes Posted","Less: Credit Notes Posted",credits),("      Payments Posted","Payments Posted",pays),("      Pay Late Chgs Taken","Pay Late Chgs Taken",late),("      CN Late Chgs Taken","CN Late Chgs Taken",credit_ded)].iter().enumerate(){stat_money(&mut p,label,&[*val],if i==0{2}else{1});statistics.insert((*key).into(),json!([money(*val)]));}
        let sub=credits+pays+late+credit_ded;p.string("                         --------------------------",1);stat_money_at(&mut p,"",sub,38,1);p.string("                                      -------------",2);let carry=brought+invoices-sub;stat_money_at(&mut p,"Balance Carried Forward",carry,38,1);p.string("                                      =============",1);statistics.insert("Balance Carried Forward".into(),json!([money(carry)]));let variance=sales_total-carry;if !variance.is_zero(){stat_money(&mut p," Out Of Balance",&[variance],2);statistics.insert("Out Of Balance".into(),json!([money(variance)]));}
        runtime::atomic(c,||{c.execute("UPDATE system SET oi_3_flag='N' WHERE slot=1",[])?;c.execute("UPDATE system_4 SET sl_os_bal_this_month=?1,sl_variance=?2 WHERE slot=4",[money(sales_total),money(variance)])?;Ok(())})?;
        invoice_print::write(&state.data,"prt-1",&p.bytes)?;if text(s,"oi_3_flag")!="N"{state.report_sort_available.store(true,std::sync::atomic::Ordering::Relaxed);}let _=(result,statistics);Ok(parse_aged(&p.bytes))
    }).map(Json)
}
fn aged_subtotal(
    p: &mut Printer,
    cust: &Record,
    current: Decimal,
    balances: [Decimal; 4],
    bal_pay: Decimal,
) {
    let mut row = p.blank();
    let limit = Decimal::from(integer(cust, "sales_limit"));
    if current > limit {
        put(&mut row, 0, 5, "Over:");
        grouped(&mut row, 5, 10, current - limit, 2, false);
    }
    put(&mut row, 17, 7, "Terms:");
    put(
        &mut row,
        24,
        4,
        &format!("{:>2}", integer(cust, "sales_credit")),
    );
    put(&mut row, 28, 13, "Credit Limit:");
    grouped(
        &mut row,
        41,
        8,
        Decimal::from(integer(cust, "sales_limit")),
        0,
        false,
    );
    put(
        &mut row,
        55,
        8,
        if current.is_sign_negative() {
            "Cr Bal:"
        } else {
            "Balance:"
        },
    );
    grouped(&mut row, 63, 11, current, 2, false);
    grouped(&mut row, 74, 13, balances[0], 2, true);
    for (i, start) in [87, 98, 109].iter().enumerate() {
        grouped(&mut row, *start, 11, balances[i + 1], 2, false);
    }
    grouped(&mut row, 120, 11, bal_pay, 2, false);
    p.after(&row, 1);
    p.string("", 1);
}
fn visible_amount(raw: &str) -> Value {
    let value = raw.trim().replace(',', "");
    if value.is_empty() {
        return Value::Null;
    }
    let negative = value.starts_with('-') || value.ends_with('-');
    let value = value.trim_matches('-').trim_start_matches('0');
    let value = if value.starts_with('.') || value.is_empty() {
        format!("0{value}")
    } else {
        value.to_string()
    };
    json!(format!(
        "{}{value}",
        if negative && value.chars().any(|c| c != '0' && c != '.') {
            "-"
        } else {
            ""
        }
    ))
}
fn parse_aged(bytes: &[u8]) -> Value {
    let output = String::from_utf8_lossy(bytes);
    let mut customers: Vec<Value> = Vec::new();
    let mut statistics = Record::new();
    let mut stats = false;
    for line in output.split(['\n', '\x0c']) {
        if line.contains("Account Statistics") {
            stats = true;
            continue;
        }
        if stats {
            let row = line.trim();
            if let Some(index) = row.find("  ") {
                let label = &row[..index];
                let rest = row[index..].trim();
                let words: Vec<_> = rest.split_whitespace().collect();
                if label
                    .chars()
                    .all(|c| c.is_ascii_alphabetic() || " %:&.".contains(c))
                    && !words.is_empty()
                    && words[0]
                        .chars()
                        .all(|c| c.is_ascii_digit() || ".,-".contains(c))
                {
                    statistics.insert(
                        label.into(),
                        json!(
                            words
                                .iter()
                                .map(|s| if s.contains('.') {
                                    visible_amount(s)
                                } else {
                                    json!(s.replace(',', ""))
                                })
                                .collect::<Vec<_>>()
                        ),
                    );
                }
            }
            continue;
        }
        if line.len() < 132 {
            continue;
        }
        let date = &line[64..74];
        let dated = date.len() == 10 && date.as_bytes()[2] == b'/' && date.as_bytes()[5] == b'/';
        let invoice = line[54..63].trim();
        if !line.starts_with(' ')
            && !invoice.is_empty()
            && invoice.bytes().all(|b| b.is_ascii_digit())
            && dated
        {
            customers.push(json!({"customer":line[..8].trim(),"name":line[9..40].trim(),"telephone":if line[41..54].trim().is_empty(){Value::Null}else{json!(line[41..54].trim())},"items":[]}));
        }
        if let Some(cust) = customers.last_mut() {
            if dated {
                let mut item = json!({"invoice":invoice.parse::<i64>().ok(),"date":format!("{}-{}-{}",&date[6..],&date[3..5],&date[..2]),"payments":visible_amount(line[119..132].trim_matches([' ','<','>']))});
                for (name, start, end) in [
                    ("current", 75, 86),
                    ("days30", 86, 97),
                    ("days60", 97, 108),
                    ("days90", 108, 119),
                ] {
                    item[name] = visible_amount(&line[start..end]);
                }
                cust["items"].as_array_mut().unwrap().push(item);
                continue;
            }
            if line.contains("Terms:") && line.contains("Balance:") {
                let parts: Vec<_> = line.split_whitespace().collect();
                if let Some(index) = parts.iter().position(|s| *s == "Balance:")
                    && parts.len() >= index + 7
                {
                    cust["terms"] = json!(line[24..28].trim().parse::<i64>().unwrap_or(0));
                    cust["creditLimit"] = json!(line[41..49].trim().replace(',', ""));
                    for (i, f) in [
                        "balance", "current", "days30", "days60", "days90", "payments",
                    ]
                    .iter()
                    .enumerate()
                    {
                        cust[f] = visible_amount(parts[index + i + 1]);
                    }
                }
            }
        }
    }
    json!({"customers":customers,"statistics":statistics})
}
fn stat_counts(p: &mut Printer, label: &str, values: &[i64], skip: usize) {
    let mut row = p.blank();
    put(&mut row, 0, 25, label);
    for (i, value) in values.iter().enumerate() {
        put(&mut row, 25 + i * 13, 13, &format!("{:>8}", value));
    }
    p.after(&row, skip);
}
fn stat_money(p: &mut Printer, label: &str, values: &[Decimal], skip: usize) {
    let mut row = p.blank();
    put(&mut row, 0, 25, label);
    for (i, value) in values.iter().enumerate() {
        grouped(&mut row, 25 + i * 13, 13, *value, 2, true);
    }
    p.after(&row, skip);
}
fn stat_money_at(p: &mut Printer, label: &str, value: Decimal, start: usize, skip: usize) {
    let mut row = p.blank();
    put(&mut row, 0, 25, label);
    grouped(&mut row, start, 13, value, 2, true);
    p.after(&row, skip);
}
