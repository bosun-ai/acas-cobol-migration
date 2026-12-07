//! Local browser navigation and customer forms over the same JSON endpoints.
use crate::{
    customers::{FLAGS, NUMBERS, TEXT_FIELDS},
    runtime::{Record, Result},
};
use axum::{http::HeaderMap, response::Html};

pub fn wants_html(headers: &HeaderMap) -> bool {
    headers
        .get("accept")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("text/html"))
}
fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn page(title: &str, body: &str, message: &str, code: &str) -> Html<String> {
    Html(format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>{title} — ACAS</title><style>body{{font:16px system-ui;max-width:1100px;margin:2rem auto;padding:1rem;background:#f6f7fa;color:#182634}}nav{{display:flex;gap:1rem;flex-wrap:wrap}}a{{color:#12538c}}label{{display:inline-flex;flex-direction:column;margin:.4rem}}input,select,button{{font:inherit;padding:.4rem}}fieldset{{margin:1rem 0;border:1px solid #9baab8}}#message{{padding:1rem;background:white;border-left:4px solid #357da5}}pre{{white-space:pre-wrap}}</style></head><body><h1>ACAS — {title}</h1><nav><a data-testid="nav-customers" href="/customers">Customers</a><a data-testid="nav-invoices" href="/invoices">Invoice Entry</a><a data-testid="nav-invoice-runs" href="/invoice-runs">Invoice Runs</a><a data-testid="nav-cash" href="/payments">Cash</a><a data-testid="nav-statements" href="/statements">Statements</a><a data-testid="nav-aged-debtors" href="/aged-debtors">Aged Debtors</a><a data-testid="nav-stock" href="/stock">Stock</a></nav><label>Operator<select data-testid="operator" id="operator"><option>a</option><option>b</option></select></label><label>Stay in ledger<input id="stays" type="checkbox"></label><p id="message" data-testid="message" data-code="{}">{}</p>{body}<script>
const op=document.getElementById('operator');op.value=sessionStorage.operator||'a';op.onchange=()=>sessionStorage.operator=op.value;
let outcomeNumber=0;
async function request(url,method,body){{const message=document.getElementById('message');try{{const response=await fetch(url,{{method,headers:{{'Content-Type':'application/json','Accept':'application/json','Operator':op.value,'Operator-Stays':String(document.getElementById('stays').checked)}},...(body?{{body:JSON.stringify(body)}}:{{}})}});const answer=await response.json();message.dataset.code=answer.error?answer.error.code:'';message.textContent=answer.error?answer.error.message:method+' '+url+' completed '+(answer.code||'')+' ('+(++outcomeNumber)+')';if(document.getElementById('result'))document.getElementById('result').textContent=JSON.stringify(answer,null,2);return answer;}}catch(error){{message.dataset.code='NETWORK_ERROR';message.textContent=String(error);}}}}
function formData(form){{const data={{}};for(const element of form.elements){{if(element.name&&element.value!=='')data[element.name]=element.value;}}return data;}}
document.querySelectorAll('form[data-api]').forEach(form=>form.onsubmit=async event=>{{event.preventDefault();const answer=await request(form.dataset.api,form.dataset.method||'POST',formData(form));if(answer&&answer.code&&form.dataset.method!=='PATCH')location.href='/customers/'+encodeURIComponent(answer.code);}});
</script></body></html>"#,
        escape(code),
        escape(message)
    ))
}
pub async fn home() -> Html<String> {
    page(
        "Sales Ledger",
        "<p>Select a business operation from the navigation.</p>",
        "Ready",
        "",
    )
}
fn fields(record: Option<&Record>) -> String {
    let mut output = String::new();
    for name in TEXT_FIELDS
        .iter()
        .map(|(field, _, _)| *field)
        .chain(FLAGS.iter().map(|(field, _)| *field))
        .chain(NUMBERS.iter().map(|(field, _, _)| *field))
        .chain(["discount"])
    {
        let value = record
            .and_then(|row| row.get(name))
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string())
            })
            .unwrap_or_else(|| {
                if FLAGS.iter().any(|(field, _)| *field == name) {
                    "N".into()
                } else {
                    String::new()
                }
            });
        output.push_str(&format!("<label>{name}<input data-testid=\"customer-{name}\" name=\"{name}\" value=\"{}\"></label>",escape(&value)));
    }
    output
}
pub async fn customers() -> Html<String> {
    page(
        "Customers",
        &format!(
            r#"<form onsubmit="event.preventDefault();location.href='/customers/'+encodeURIComponent(this.code.value)"><label>Customer code<input name="code" data-testid="customer-code" maxlength="7"></label><button>Look Up</button></form><h2>Create Customer</h2><form data-api="/customers"><label>New code<input name="code" maxlength="6"></label><fieldset>{}</fieldset><button>Create Customer</button></form><pre id="result"></pre>"#,
            fields(None)
        ),
        "Customer navigation",
        "",
    )
}
pub fn customer(answer: Result<Record>) -> Html<String> {
    match answer {
        Ok(record) => {
            let code = record["code"].as_str().unwrap_or("");
            let mut body = format!(
                r#"<h2>{}</h2><label>Code<input data-testid="customer-code" value="{}" readonly></label><form data-api="/customers/{}" data-method="PATCH"><fieldset>{}</fieldset><button>Save Changes</button></form><button onclick="request(location.pathname+'?dormant=true','DELETE')">Make Dormant</button><button onclick="request(location.pathname+'?dormant=false','DELETE')">Delete Customer</button><button onclick="request(location.pathname+'/ledger','GET')">Ledger Enquiry</button>"#,
                escape(record["name"].as_str().unwrap_or("")),
                escape(code),
                escape(code),
                fields(Some(&record))
            );
            for field in [
                "unappliedBalance",
                "currentBalance",
                "lastInvoice",
                "lastPayment",
            ] {
                body.push_str(&format!("<label>{field}<input data-testid=\"customer-{field}\" value=\"{}\" readonly></label>",escape(record[field].as_str().unwrap_or(""))));
            }
            body.push_str("<pre id=\"result\"></pre>");
            page("Customer Record", &body, &format!("Displayed {code}"), "")
        }
        Err(error) => page(
            "Customer Record",
            "<a href=\"/customers\">Back to customers</a>",
            &error.message,
            &error.code,
        ),
    }
}
pub async fn invoices() -> Html<String> {
    page(
        "Invoice Entry",
        r#"<form id="invoice-form"><label>Invoice number (blank for new)<input id="invoice-number" inputmode="numeric"></label><button type="button" onclick="request('/invoices/'+document.getElementById('invoice-number').value,'GET')">Read Invoice</button><label>Customer<input name="customer" data-testid="invoice-customer"></label><label>Date<input name="date" type="date"></label><label>Reference<input name="reference" maxlength="10"></label><label>Order<input name="order" maxlength="10"></label><label>Type<select name="type"><option value="2">Account</option><option value="1">Receipt</option><option value="3">Credit Note</option><option value="4">Pro-Forma</option></select></label><div id="lines"><fieldset class="invoice-line"><label>Item<input name="item" data-testid="invoice-line-item"></label><label>Quantity<input name="quantity" data-testid="invoice-line-quantity"></label><label>Discount<input name="discount" data-testid="invoice-line-discount"></label><label>VAT<input name="vat" data-testid="invoice-line-vat"></label></fieldset></div><button type="button" data-testid="invoice-add-line" onclick="const line=document.querySelector('.invoice-line').cloneNode(true);line.querySelectorAll('input').forEach(input=>input.value='');document.getElementById('lines').append(line)">Add Line</button><fieldset><label>Days<input name="days"></label><label>Carriage<input name="carriage"></label><label>Carriage VAT<input name="carriageVat"></label><label>Late Charge<input name="lateCharge"></label><label>Late Charge Days<input name="lateChargeDays"></label></fieldset><label>Abort on credit warning<input id="abort-warning" type="checkbox"></label><button data-testid="invoice-submit">Store Invoice</button></form><pre id="result"></pre><script>document.getElementById('invoice-form').onsubmit=event=>{event.preventDefault();const form=event.target;const data={};for(const element of form.elements){if(element.name&&element.value!==''&&!element.closest('.invoice-line'))data[element.name]=element.value;}data.lines=Array.from(document.querySelectorAll('.invoice-line')).map(formData);if(document.getElementById('abort-warning').checked)data.abortOnWarning=true;const number=document.getElementById('invoice-number').value;request('/invoices'+(number?'/'+number:''),number?'PATCH':'POST',data);};</script>"#,
        "Invoice entry ready",
        "",
    )
}
pub async fn invoice_runs() -> Html<String> {
    page(
        "Invoice Runs",
        r#"<p>Invoice printing, proof and sales ledger posting.</p><button onclick="invoiceRun('print')">Print Invoices</button><button onclick="invoiceRun('proof')">Proof And VAT Reconciliation</button><label>Confirm posting<select id="post-confirm"><option>NO</option><option>YES</option></select></label><button onclick="invoiceRun('post')">Post To Ledger</button><div id="report"></div><pre id="result"></pre><script>async function invoiceRun(action){const answer=await request('/invoices/'+action,'POST',action==='post'?{confirm:document.getElementById('post-confirm').value}:{});const report=document.getElementById('report');report.replaceChildren();if(!answer||answer.error)return;const result=answer.posting||answer;for(const line of result.entries||result.invoices||[]){const element=document.createElement('pre');element.dataset.testid='report-line';element.textContent=JSON.stringify(line,null,2);report.append(element);}if(result.totals){const total=document.createElement('pre');total.dataset.testid='report-total';total.textContent=JSON.stringify(result.totals,null,2);report.append(total);}}</script>"#,
        "Invoice runs ready",
        "",
    )
}
pub async fn cash() -> Html<String> {
    page(
        "Cash Entry",
        r#"<form id="payment-form"><label>Customer<input name="customer" data-testid="payment-customer" maxlength="7"></label><label>Amount<input name="amount" data-testid="payment-amount"></label><label>Date<input name="date" type="date"></label><label>Allocations (comma separated)<input id="allocations"></label><label>Take deduction<select id="take-deduction"><option value="true">Yes</option><option value="false">No</option></select></label><label>Use unapplied cash<input id="use-unapplied" type="checkbox"></label><button data-testid="payment-submit">Enter Payment</button></form><button onclick="cashRun('proof')">Payment Proof</button><label>Confirm posting<select id="cash-confirm"><option>NO</option><option>YES</option></select></label><button onclick="cashRun('post')">Post Payments</button><div id="report"></div><pre id="result"></pre><script>document.getElementById('payment-form').onsubmit=event=>{event.preventDefault();const data=formData(event.target);data.takeDeduction=document.getElementById('take-deduction').value==='true';data.useUnapplied=document.getElementById('use-unapplied').checked;const allocations=document.getElementById('allocations').value;if(allocations)data.allocations=allocations.split(',').map(value=>value.trim());request('/payments','POST',data);};async function cashRun(action){const answer=await request('/payments/'+action,'POST',action==='post'?{confirm:document.getElementById('cash-confirm').value}:{});showReport(answer);}function showReport(answer){const report=document.getElementById('report');report.replaceChildren();if(!answer||answer.error)return;for(const line of answer.entries||answer.payments||[]){const element=document.createElement('pre');element.dataset.testid='report-line';element.textContent=JSON.stringify(line,null,2);report.append(element);}const total=document.createElement('pre');total.dataset.testid='report-total';total.textContent=JSON.stringify(answer.totals||{},null,2);report.append(total);}</script>"#,
        "Payment entry ready",
        "",
    )
}
pub async fn statements() -> Html<String> {
    page(
        "Statements",
        r#"<p>Customer statement runs.</p><form id="statement-form"><label>Account prefix<input name="account" maxlength="7"></label><label>Message line 1<input name="message1" maxlength="64"></label><label>Message line 2<input name="message2" maxlength="64"></label><button>Print Statements</button></form><div id="report"></div><pre id="result"></pre><script>document.getElementById('statement-form').onsubmit=async event=>{event.preventDefault();const answer=await request('/statements','POST',formData(event.target));const report=document.getElementById('report');report.replaceChildren();if(!answer||answer.error)return;for(const statement of answer.statements||[]){for(const line of statement.items||[]){const element=document.createElement('pre');element.dataset.testid='report-line';element.textContent=JSON.stringify(line,null,2);report.append(element);}const total=document.createElement('pre');total.dataset.testid='report-total';total.textContent=JSON.stringify(statement,null,2);report.append(total);}};</script>"#,
        "Statements ready",
        "",
    )
}
pub async fn aged_debtors() -> Html<String> {
    page(
        "Aged Debtors",
        r#"<p>Ageing and debtor statistics. Open items are reread for every run.</p><button onclick="agedRun()">Print Aged Debtors</button><div id="report"></div><pre id="result"></pre><script>async function agedRun(){const answer=await request('/aged-debtors','POST',{});const report=document.getElementById('report');report.replaceChildren();if(!answer||answer.error)return;for(const customer of answer.customers||[]){const element=document.createElement('pre');element.dataset.testid='report-line';element.textContent=JSON.stringify(customer,null,2);report.append(element);}const total=document.createElement('pre');total.dataset.testid='report-total';total.textContent=JSON.stringify(answer.statistics,null,2);report.append(total);}</script>"#,
        "Aged debtors ready",
        "",
    )
}
pub async fn stock() -> Html<String> {
    page(
        "Stock Control",
        &format!(
            r#"<h2>Items</h2><form onsubmit="event.preventDefault();location.href='/items/'+encodeURIComponent(this.stockNumber.value)"><label>Stock number<input name="stockNumber" maxlength="13"></label><button>Look Up</button></form><button onclick="request('/items','GET')">Browse Items</button><form data-api="/items"><h3>Create Item</h3>{}<button>Create Item</button></form><h2>Movements</h2><form data-api="/movements/additions"><label>Item<input name="item"></label><label>Quantity<input name="quantity"></label><label>Unit Cost<input name="unitCost"></label><button>Receive Stock</button></form><form data-api="/movements/deductions"><label>Item<input name="item"></label><label>Quantity<input name="quantity"></label><button>Deduct Stock</button></form><h2>Orders</h2><form data-api="/orders"><label>Item<input name="item"></label><label>On Order<input name="onOrder"></label><label>Back Ordered<input name="backOrdered"></label><label>Ordered<input type="date" name="dateOrdered"></label><label>Due<input type="date" name="dateDue"></label><button>Save Order</button></form><h2>Audit And Close</h2><button onclick="request('/audit','GET')">Audit</button><button onclick="request('/audit/period-end','POST',{{clearAudit:false}})">Run Audit Reports</button><button onclick="request('/audit/period-end','POST',{{clearAudit:true}})">Run And Clear Audit</button><button onclick="request('/end-of-cycle','POST',{{clearPeriod:true,clearYear:false}})">Close Period</button><button onclick="request('/end-of-cycle','POST',{{clearPeriod:true,clearYear:true}})">Close Year</button><h2>Reports</h2><form id="stock-reports" onsubmit="event.preventDefault();const data=formData(this);const kind=data.report;delete data.report;request('/reports/'+kind,'POST',data)"><select name="report"><option>valuation</option><option>reorder</option><option>activity</option></select><label>Selection<select name="selection"><option>all</option><option>understocked</option><option>out-of-stock</option><option>on-order</option><option>current-period</option><option>to-date</option></select></label><label>From Stock<input name="fromStockNumber"></label><label>To Stock<input name="toStockNumber"></label><label>From Abbrev<input name="fromAbbrev"></label><label>To Abbrev<input name="toAbbrev"></label><button>Print Report</button></form><h2>Business Date</h2><button onclick="request('/business-date','GET')">Read Date</button><form data-api="/business-date" data-method="PUT"><input type="date" name="date"><button>Set Date</button></form><pre id="result"></pre>"#,
            stock_fields(None)
        ),
        "Stock navigation ready",
        "",
    )
}

fn stock_fields(record: Option<&serde_json::Value>) -> String {
    crate::stock::TEXT_FIELDS.iter().map(|(field,_,_)|*field)
        .chain(crate::stock::NUM_FIELDS.iter().map(|(field,_)|*field))
        .chain(crate::stock::MONEY_FIELDS.iter().map(|(field,_,_,_)|*field))
        .chain(["dateOrdered","dateDue"])
        .filter(|field|record.is_none()||*field!="stockNumber")
        .map(|field|{let value=record.and_then(|r|r.get(field)).filter(|v|!v.is_null()).map(|v|v.as_str().map(str::to_owned).unwrap_or_else(||v.to_string())).unwrap_or_default();format!("<label>{field}<input name=\"{field}\" data-testid=\"stock-{field}\" value=\"{}\"></label>",escape(&value))}).collect()
}
/// Stock maintenance uses the same operator and outcome controls as sales.
pub fn stock_record(answer: Result<serde_json::Value>) -> Html<String> {
    match answer {
        Ok(record) => {
            let key = record["stockNumber"].as_str().unwrap_or("");
            page(
                "Stock Item",
                &format!(
                    r#"<a href="/stock">Stock Menu</a><form data-api="/items/{}" data-method="PATCH">{}<button>Save Item</button></form><button onclick="request(location.pathname,'DELETE')">Delete Item</button><form onsubmit="event.preventDefault();request(location.pathname+'/renumber','POST',formData(this))"><label>New Number<input name="newStockNumber"></label><label>New Abbrev<input name="newAbbrev"></label><button>Renumber</button></form><pre id="result">{}</pre>"#,
                    escape(key),
                    stock_fields(Some(&record)),
                    escape(&serde_json::to_string_pretty(&record).unwrap_or_default())
                ),
                &format!("Displayed {key}"),
                "",
            )
        }
        Err(error) => page(
            "Stock Item",
            "<a href=\"/stock\">Stock Menu</a>",
            &error.message,
            &error.code,
        ),
    }
}
