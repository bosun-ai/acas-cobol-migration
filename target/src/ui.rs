//! Self-contained browser interface using the same HTTP operations as API clients.
use crate::customers::TEXT_FIELDS;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Render a local-only navigation or operation page, optionally loading a customer.
pub fn page(title: &str, code: &str) -> String {
    let mut content = String::new();
    if title == "Customer" || title == "Customers" {
        content.push_str("<label>Customer number <input id='code' data-testid='customer-code'></label><button onclick='loadCustomer()'>Enquire</button><form id='customer-form'>");
        for (field, _, width) in TEXT_FIELDS {
            content.push_str(&format!("<label>{field}<input name='{field}' maxlength='{width}' data-testid='customer-{field}'></label>"));
        }
        for field in [
            "lateCharges",
            "minimumBalance",
            "lateLetters",
            "maximumLateCharge",
            "creditPeriod",
            "emailInvoices",
            "emailStatements",
            "emailLetters",
            "creditLimit",
            "discount",
        ] {
            content.push_str(&format!(
                "<label>{field}<input name='{field}' data-testid='customer-{field}'></label>"
            ));
        }
        for field in [
            "unappliedBalance",
            "currentBalance",
            "lastInvoice",
            "lastPayment",
        ] {
            content.push_str(&format!("<label>{field}<input readonly name='{field}' data-testid='customer-{field}'></label>"));
        }
        content.push_str("<button type='button' onclick='saveCustomer(false)'>Create</button><button type='button' onclick='saveCustomer(true)'>Amend</button><button type='button' onclick='deleteCustomer(true)'>Mark dormant</button><button type='button' onclick='deleteCustomer(false)'>Delete</button><button type='button' onclick='ledger()'>Ledger</button></form><pre id='result'></pre>");
    } else if title == "Invoices" {
        content.push_str("<form id='invoice-form'><label>Customer<input name='customer' data-testid='invoice-customer'></label>");
        for field in [
            "date",
            "reference",
            "order",
            "type",
            "days",
            "carriage",
            "carriageVat",
            "lateCharge",
            "lateChargeDays",
        ] {
            content.push_str(&format!(
                "<label>{field}<input name='{field}' data-testid='invoice-{field}'></label>"
            ));
        }
        content.push_str("<fieldset id='lines'><legend>Invoice lines</legend><div class='invoice-line'><input data-testid='invoice-line-item' placeholder='Item'><input data-testid='invoice-line-quantity' placeholder='Quantity'><input data-testid='invoice-line-discount' placeholder='Discount'><input data-testid='invoice-line-vat' placeholder='VAT'></div></fieldset><button type='button' data-testid='invoice-add-line' onclick='addInvoiceLine()'>Add line</button><button type='button' data-testid='invoice-submit' onclick='invoice()'>Enter invoice</button></form><pre id='invoice-result'></pre>");
    } else if title == "invoice-runs" {
        content.push_str("<button onclick='invoiceRun(\"print\")'>Print invoices</button><button onclick='invoiceRun(\"proof\")'>Invoice proof</button><button onclick='invoiceRun(\"post\")'>Post invoices</button><select id='confirm'><option>YES</option><option>NO</option></select><div id='report'></div>");
    } else if title == "Cash" {
        content.push_str("<label>Customer<input data-testid='payment-customer'></label><label>Amount<input data-testid='payment-amount'></label><label>Date<input type='date' data-testid='payment-date'></label><label>Allocations (comma separated)<input data-testid='payment-allocations'></label><label>Take deduction<input type='checkbox' checked id='take-deduction'></label><label>Use unapplied<input type='checkbox' id='use-unapplied'></label><button data-testid='payment-submit' onclick='payment()'>Enter payment</button><button onclick='cashRun(\"/payments/proof\")'>Payment proof</button><select id='cash-confirm'><option>YES</option><option>NO</option></select><button onclick='cashRun(\"/payments/post\")'>Post payments</button><div id='report'></div>");
    } else if title == "Statements" {
        content.push_str("<form id='statement-form'><label>Account prefix<input name='account' maxlength='7'></label><label>Message 1<input name='message1' maxlength='64'></label><label>Message 2<input name='message2' maxlength='64'></label><button type='button' onclick='statement()'>Print statements</button></form><div id='report'></div>");
    } else if title == "Aged debtors" {
        content.push_str("<p>Recompute outstanding invoices and account statistics from current ledger items.</p><button onclick='cashRun(\"/aged-debtors\")'>Run aged debtors</button><div id='report'></div>");
    } else if title == "business-date" {
        content.push_str("<input type='date' id='date'><button onclick='request(\"/business-date\",\"PUT\",{date:document.getElementById(\"date\").value})'>Set business date</button>");
    } else if title == "Stock" {
        content.push_str("<a href='/pages/items'>Items</a> <a href='/pages/movements'>Movements</a> <a href='/pages/orders'>Orders</a> <a href='/pages/audit'>Audit</a> <a href='/pages/reports'>Reports</a> <a href='/pages/end-of-cycle'>End of cycle</a> <a href='/pages/business-date'>Business date</a>");
    } else if title == "items" {
        content.push_str("<label>Stock number<input id='stock-key' maxlength='13' data-testid='stock-number'></label><button onclick='loadItem()'>Enquire</button><button onclick='listItems()'>List items</button><form id='stock-form'>");
        for (field, width) in [
            ("abbrev", 7),
            ("description", 32),
            ("location", 10),
            ("supplier1", 7),
            ("supplier2", 7),
            ("supplier3", 7),
            ("salesAnalysisCode", 2),
            ("purchaseAnalysisCode", 2),
            ("quantityHeld", 6),
            ("reorderPoint", 6),
            ("reorderQuantity", 6),
            ("onOrder", 6),
            ("backOrdered", 6),
            ("salesOrdersOutstanding", 6),
            ("retailPrice", 10),
            ("averageCost", 12),
            ("stockValue", 12),
        ] {
            content.push_str(&format!("<label>{field}<input name='{field}' maxlength='{width}' data-testid='stock-{field}'></label>"));
        }
        content.push_str("<label>Services only<input name='servicesOnly' type='checkbox'></label><label>Ordered<input name='dateOrdered' type='date'></label><label>Due<input name='dateDue' type='date'></label><button type='button' onclick='saveItem(false)'>Create</button><button type='button' onclick='saveItem(true)'>Amend</button><button type='button' onclick='deleteItem()'>Delete</button></form><fieldset><legend>Renumber</legend><input id='new-stock' maxlength='13' placeholder='New stock number'><input id='new-abbrev' maxlength='7' placeholder='New abbreviation'><button onclick='renumberItem()'>Renumber</button></fieldset><div id='report'></div>");
    } else if title == "movements" {
        content.push_str("<form id='stock-form'><label>Item or abbreviation<input name='item' maxlength='13'></label><label>Quantity (negative reverses)<input name='quantity' type='number' min='-999999' max='999999'></label><label>Unit cost<input name='unitCost' inputmode='decimal'></label><button type='button' onclick='stockRun(\"/movements/additions\")'>Add stock</button><button type='button' onclick='stockRun(\"/movements/deductions\")'>Deduct stock</button></form><div id='report'></div>");
    } else if title == "orders" {
        content.push_str("<form id='stock-form'><label>Item or abbreviation<input name='item' maxlength='13'></label><label>On order<input name='onOrder' type='number' min='0' max='999999'></label><label>Back ordered<input name='backOrdered' type='number' min='0' max='999999'></label><label>Ordered<input name='dateOrdered' type='date'></label><label>Due<input name='dateDue' type='date'></label><button type='button' onclick='stockRun(\"/orders\")'>Update order</button></form><div id='report'></div>");
    } else if title == "audit" {
        content.push_str("<button onclick='showCashRequest(\"/audit\")'>Read audit</button><label>Clear audit<input type='checkbox' id='clear-audit'></label><button onclick='periodEnd()'>Run period-end audit</button><div id='report'></div>");
    } else if title == "reports" {
        content.push_str("<label>Report<select id='stock-report'><option>valuation</option><option>reorder</option><option>activity</option></select></label><form id='stock-form'><label>Selection<select name='selection'><option>all</option><option>understocked</option><option>out-of-stock</option><option>on-order</option><option>current-period</option><option>to-date</option></select></label>");
        for field in ["fromStockNumber", "toStockNumber", "fromAbbrev", "toAbbrev"] {
            content.push_str(&format!("<label>{field}<input name='{field}'></label>"));
        }
        content.push_str("<button type='button' onclick='stockRun(\"/reports/\"+document.getElementById(\"stock-report\").value)'>Print report</button></form><div id='report'></div>");
    } else if title == "end-of-cycle" {
        content.push_str("<p>Run audit reports before clearing period or year counters.</p><form id='stock-form'><label>Clear period<input name='clearPeriod' type='checkbox'></label><label>Clear year<input name='clearYear' type='checkbox'></label><button type='button' onclick='stockRun(\"/end-of-cycle\")'>Close cycle</button></form><div id='report'></div>");
    }
    let mut navigation = String::new();
    for (id, label, path) in [
        ("customers", "Customers", "/customers"),
        ("invoices", "Invoices", "/invoices"),
        ("invoice-runs", "Invoice runs", "/pages/invoice-runs"),
        ("cash", "Cash", "/payments"),
        ("statements", "Statements", "/statements"),
        ("aged-debtors", "Aged debtors", "/aged-debtors"),
        ("stock", "Stock", "/items"),
    ] {
        navigation.push_str(&format!(
            "<a data-testid='nav-{id}' href='{path}'>{label}</a> "
        ));
    }
    format!(
        r#"<!doctype html><html lang="en"><meta charset="utf-8"><title>ACAS — {title}</title><style>body{{font:16px sans-serif;max-width:1100px;margin:2rem auto;color:#182b3a}}nav{{padding:1rem;background:#edf2f5}}label{{display:inline-flex;flex-direction:column;margin:.5rem}}input,select,button{{font:inherit;padding:.4rem}}button{{margin:.3rem}}#message{{padding:1rem;border:1px solid #bac8d0;min-height:1rem}}</style><nav>{navigation}</nav><h1>{title}</h1><label>Operator<select data-testid="operator" id="operator"><option>a</option><option>b</option></select></label><p data-testid="message" id="message" data-code="">Ready</p><main>{content}</main><script>
const initialCode={initial}; let loaded=false; let outcomeNumber=0; const message=document.getElementById('message');
document.getElementById('operator').value=localStorage.getItem('operator')||'a';
document.getElementById('operator').onchange=e=>localStorage.setItem('operator',e.target.value);
async function request(path,method='GET',body){{try{{const response=await fetch(path,{{method,headers:{{'Content-Type':'application/json','Accept':'application/json','Operator':document.getElementById('operator').value}},body:body===undefined?undefined:JSON.stringify(body)}});const value=await response.json();message.dataset.code=value.error?.code||'';message.textContent=value.error?value.error.message:method+' '+path+' completed ('+(++outcomeNumber)+')';if(!response.ok)return null;return value;}}catch(error){{message.dataset.code='STORE_ERROR';message.textContent=error.message;return null;}}}}
function code(){{return document.getElementById('code').value;}}
async function loadCustomer(){{const value=await request('/customers/'+encodeURIComponent(code()));if(!value)return;loaded=true;for(const input of document.querySelectorAll('#customer-form input'))input.value=value[input.name]??'';}}
async function saveCustomer(amend){{let body={{}};for(const input of document.querySelectorAll('#customer-form input')){{if(input.readOnly||input.value==='')continue;body[input.name]=['minimumBalance','maximumLateCharge','creditPeriod','creditLimit'].includes(input.name)?Number(input.value):input.value;}}if(!amend)body.code=code();const value=await request(amend?'/customers/'+encodeURIComponent(code()):'/customers',amend?'PATCH':'POST',body);if(value)document.getElementById('code').value=value.code;}}
async function deleteCustomer(dormant){{await request('/customers/'+encodeURIComponent(code())+'?dormant='+dormant,'DELETE');}}
async function ledger(){{const value=await request('/customers/'+encodeURIComponent(code())+'/ledger');document.getElementById('result').textContent=JSON.stringify(value,null,2);}}
function addInvoiceLine(){{const line=document.querySelector('.invoice-line').cloneNode(true);for(const input of line.querySelectorAll('input'))input.value='';document.getElementById('lines').append(line);}}
async function invoice(){{let body={{lines:[]}};for(const input of document.querySelectorAll('#invoice-form input[name]')){{if(input.value!=='')body[input.name]=['type','days','lateChargeDays'].includes(input.name)?Number(input.value):input.value;}}for(const row of document.querySelectorAll('.invoice-line')){{let line={{}};for(const field of ['item','quantity','discount','vat']){{const value=row.querySelector('[data-testid="invoice-line-'+field+'"]').value;if(value!=='')line[field]=['quantity','vat'].includes(field)?Number(value):value;}}if(Object.keys(line).length)body.lines.push(line);}}const result=await request('/invoices','POST',body);document.getElementById('invoice-result').textContent=JSON.stringify(result,null,2);}}
async function payment(){{let body={{}};for(const field of ['customer','amount','date']){{const value=document.querySelector('[data-testid="payment-'+field+'"]').value;if(value!=='')body[field]=value;}}const allocations=document.querySelector('[data-testid="payment-allocations"]').value;if(allocations!=='')body.allocations=allocations.split(',').map(value=>value.trim());body.takeDeduction=document.getElementById('take-deduction').checked;body.useUnapplied=document.getElementById('use-unapplied').checked;showCash(await request('/payments','POST',body));}}
function showCash(value){{const report=document.getElementById('report');report.replaceChildren();if(!value)return;for(const entry of value.entries||value.payments||value.statements||value.customers||value.appropriations||value.items||value.additions||[]){{const line=document.createElement('pre');line.dataset.testid='report-line';line.textContent=JSON.stringify(entry,null,2);report.append(line);}}const total=document.createElement('pre');total.dataset.testid='report-total';total.textContent=JSON.stringify(value.totals||value.statistics||value,null,2);report.append(total);}}
function stockBody(){{const body={{}};for(const input of document.querySelectorAll('#stock-form input,#stock-form select')){{if(input.type==='checkbox')body[input.name]=input.checked;else if(input.value!=='')body[input.name]=['quantity','quantityHeld','onOrder','backOrdered','reorderPoint','reorderQuantity','salesOrdersOutstanding'].includes(input.name)?Number(input.value):input.value;else if(input.type==='date')body[input.name]=null;}}return body;}}
function stockKey(){{return document.getElementById('stock-key').value;}}
async function loadItem(){{const value=await request('/items/'+encodeURIComponent(stockKey()));if(!value)return;for(const input of document.querySelectorAll('#stock-form input')){{if(input.type==='checkbox')input.checked=value[input.name];else input.value=value[input.name]??'';}}showCash(value);}}
async function listItems(){{showCash(await request('/items'));}}
async function saveItem(amend){{let body=stockBody();if(amend)delete body.abbrev;else body.stockNumber=stockKey();showCash(await request(amend?'/items/'+encodeURIComponent(stockKey()):'/items',amend?'PATCH':'POST',body));}}
async function deleteItem(){{await request('/items/'+encodeURIComponent(stockKey()),'DELETE');}}
async function renumberItem(){{const body={{newStockNumber:document.getElementById('new-stock').value,newAbbrev:document.getElementById('new-abbrev').value}};const value=await request('/items/'+encodeURIComponent(stockKey())+'/renumber','POST',body);if(value)document.getElementById('stock-key').value=value.stockNumber;showCash(value);}}
async function stockRun(path){{const body=stockBody();if(path==='/movements/deductions')delete body.unitCost;showCash(await request(path,'POST',body));}}
async function showCashRequest(path){{showCash(await request(path));}}
async function periodEnd(){{showCash(await request('/audit/period-end','POST',{{clearAudit:document.getElementById('clear-audit').checked}}));}}
async function cashRun(path){{showCash(await request(path,'POST',path==='/payments/post'?{{confirm:document.getElementById('cash-confirm').value}}:{{}}));}}
async function statement(){{let body={{}};for(const input of document.querySelectorAll('#statement-form input'))if(input.value!=='')body[input.name]=input.value;showCash(await request('/statements','POST',body));}}
async function invoiceRun(run){{const value=await request('/invoices/'+run,'POST',run==='post'?{{confirm:document.getElementById('confirm').value}}:{{}});const report=document.getElementById('report');report.replaceChildren();if(value){{for(const entry of value.entries||value.invoices||value.posting?.entries||[]){{const line=document.createElement('pre');line.dataset.testid='report-line';line.textContent=JSON.stringify(entry,null,2);report.append(line);}}const total=document.createElement('pre');total.dataset.testid='report-total';total.textContent=JSON.stringify(value.totals||value.posting?.totals||{{}},null,2);report.append(total);}}}}
if(document.getElementById('code')){{document.getElementById('code').value=initialCode;if(initialCode)loadCustomer();}}
</script></html>"#,
        title = escape(title),
        initial = serde_json::to_string(code).unwrap().replace('<', "\\u003c")
    )
}
