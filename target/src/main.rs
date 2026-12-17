//! ACAS sales HTTP entrypoint. Every business request opens its own store transaction.
mod cash;
mod customers;
mod invoices;
mod stock;
mod store;
mod ui;

use axum::{
    Json, Router,
    extract::{Path, Query, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Clone)]
struct App {
    data: PathBuf,
    owner: Arc<Mutex<Option<String>>>,
}

type Answer = Result<Value, store::Error>;

fn operate(app: &App, headers: &HeaderMap, stock: bool, action: impl FnOnce() -> Answer) -> Answer {
    let operator = headers
        .get("operator")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("a");
    let stays = headers.get("operator-stays").and_then(|v| v.to_str().ok()) == Some("true");
    let mut owner = app.owner.lock().unwrap_or_else(|e| e.into_inner());
    if owner.as_deref().is_some_and(|held| held != operator) {
        return Err(store::Error::refusal(
            if stock { "ST004" } else { "SYSTEM_FILE_IN_USE" },
            if stock {
                "ST004 Problem with opening system file. Hit return to clear"
            } else {
                "Problem with opening system file. Hit return to clear"
            },
        ));
    }
    let result = action();
    *owner = if stays {
        Some(operator.to_owned())
    } else {
        None
    };
    result
}

fn response(answer: Answer) -> Response {
    match answer {
        Ok(value) => Json(value).into_response(),
        Err(error) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error":{"code":error.code,"message":error.message}})),
        )
            .into_response(),
    }
}

async fn customer_get(
    State(app): State<App>,
    Path(code): Path<String>,
    headers: HeaderMap,
) -> Response {
    if headers
        .get("accept")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("text/html"))
    {
        return Html(ui::page("Customer", &code)).into_response();
    }
    response(operate(&app, &headers, false, || {
        customers::get(&app.data, &code)
    }))
}
async fn customer_ledger(
    State(app): State<App>,
    Path(code): Path<String>,
    headers: HeaderMap,
) -> Response {
    response(operate(&app, &headers, false, || {
        customers::ledger(&app.data, &code)
    }))
}
async fn customer_create(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    response(operate(&app, &headers, false, || {
        let Json(body) = body.map_err(|_| store::Error::validation())?;
        customers::save(&app.data, None, &body)
    }))
}
async fn customer_amend(
    State(app): State<App>,
    Path(code): Path<String>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    response(operate(&app, &headers, false, || {
        let Json(body) = body.map_err(|_| store::Error::validation())?;
        customers::save(&app.data, Some(&code), &body)
    }))
}
async fn customer_delete(
    State(app): State<App>,
    Path(code): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    response(operate(&app, &headers, false, || {
        if query.keys().any(|k| k != "dormant") {
            return Err(store::Error::validation());
        }
        let dormant = match query.get("dormant").map(String::as_str).unwrap_or("false") {
            "true" | "True" => true,
            "false" | "False" => false,
            _ => return Err(store::Error::validation()),
        };
        customers::delete(&app.data, &code, dormant)
    }))
}
async fn date_get(State(app): State<App>, headers: HeaderMap) -> Response {
    response(operate(&app, &headers, true, || {
        customers::business_date(&app.data, None)
    }))
}
async fn date_set(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    response(operate(&app, &headers, true, || {
        let Json(body) = body.map_err(|_| store::Error::validation())?;
        customers::business_date(&app.data, Some(&body))
    }))
}
async fn home() -> Html<String> {
    Html(ui::page("ACAS", ""))
}
async fn invoice_get(
    State(app): State<App>,
    Path(invoice): Path<i64>,
    headers: HeaderMap,
) -> Response {
    response(operate(&app, &headers, false, || {
        invoices::get(&app.data, invoice)
    }))
}
async fn invoice_create(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    response(operate(&app, &headers, false, || {
        let Json(body) = body.map_err(|_| store::Error::validation())?;
        invoices::save(&app.data, None, &body)
    }))
}
async fn invoice_amend(
    State(app): State<App>,
    Path(invoice): Path<i64>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    response(operate(&app, &headers, false, || {
        let Json(body) = body.map_err(|_| store::Error::validation())?;
        invoices::save(&app.data, Some(invoice), &body)
    }))
}
async fn invoice_run(
    State(app): State<App>,
    axum::extract::OriginalUri(uri): axum::extract::OriginalUri,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    response(operate(&app, &headers, false, || {
        let Json(body) = body.map_err(|_| store::Error::validation())?;
        match uri.path().rsplit('/').next().unwrap_or("") {
            "print" => {
                if body.as_object().is_none_or(|object| !object.is_empty()) {
                    return Err(store::Error::validation());
                }
                invoices::print(&app.data)
            }
            "proof" => {
                if body.as_object().is_none_or(|object| !object.is_empty()) {
                    return Err(store::Error::validation());
                }
                invoices::proof(&app.data)
            }
            "post" => invoices::post(&app.data, &body),
            _ => Err(store::Error::validation()),
        }
    }))
}
async fn customers_page() -> Html<String> {
    Html(ui::page("Customers", ""))
}
async fn cash_operation(
    State(app): State<App>,
    axum::extract::OriginalUri(uri): axum::extract::OriginalUri,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    response(operate(&app, &headers, false, || {
        let Json(body) = body.map_err(|_| store::Error::validation())?;
        match uri.path() {
            "/payments" => cash::enter(&app.data, &body),
            "/payments/proof" => cash::proof(&app.data, &body),
            "/payments/post" => cash::post(&app.data, &body),
            "/statements" => cash::statement(&app.data, &body),
            "/aged-debtors" => cash::aged(&app.data, &body),
            _ => Err(store::Error::validation()),
        }
    }))
}
async fn navigation(Path(page): Path<String>) -> Html<String> {
    Html(ui::page(&page, ""))
}

async fn stock_items(State(app): State<App>, headers: HeaderMap) -> Response {
    if headers
        .get("accept")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("text/html"))
    {
        return Html(ui::page("Stock", "")).into_response();
    }
    response(operate(&app, &headers, true, || stock::items(&app.data)))
}
async fn stock_item(
    State(app): State<App>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Response {
    response(operate(&app, &headers, true, || {
        stock::item(&app.data, &key)
    }))
}
async fn stock_item_blank(State(app): State<App>, headers: HeaderMap) -> Response {
    response(operate(&app, &headers, true, || stock::item(&app.data, "")))
}
async fn stock_create(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    response(operate(&app, &headers, true, || {
        let Json(body) = body.map_err(|_| store::Error::validation())?;
        stock::save(&app.data, None, &body)
    }))
}
async fn stock_amend(
    State(app): State<App>,
    Path(key): Path<String>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    response(operate(&app, &headers, true, || {
        let Json(body) = body.map_err(|_| store::Error::validation())?;
        stock::save(&app.data, Some(&key), &body)
    }))
}
async fn stock_amend_blank(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    response(operate(&app, &headers, true, || {
        let Json(body) = body.map_err(|_| store::Error::validation())?;
        stock::save(&app.data, Some(""), &body)
    }))
}
async fn stock_delete(
    State(app): State<App>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Response {
    response(operate(&app, &headers, true, || {
        stock::maintain(&app.data, &key, None)
    }))
}
async fn stock_delete_blank(State(app): State<App>, headers: HeaderMap) -> Response {
    response(operate(&app, &headers, true, || {
        stock::maintain(&app.data, "", None)
    }))
}
async fn stock_renumber_blank(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    response(operate(&app, &headers, true, || {
        let Json(body) = body.map_err(|_| store::Error::validation())?;
        stock::maintain(&app.data, "", Some(&body))
    }))
}
async fn stock_renumber(
    State(app): State<App>,
    Path(key): Path<String>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    response(operate(&app, &headers, true, || {
        let Json(body) = body.map_err(|_| store::Error::validation())?;
        stock::maintain(&app.data, &key, Some(&body))
    }))
}
async fn stock_audit(State(app): State<App>, headers: HeaderMap) -> Response {
    response(operate(&app, &headers, true, || stock::audit(&app.data)))
}
async fn stock_operation(
    State(app): State<App>,
    axum::extract::OriginalUri(uri): axum::extract::OriginalUri,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    response(operate(&app, &headers, true, || {
        let Json(body) = body.map_err(|_| store::Error::validation())?;
        match uri.path() {
            "/movements/additions" => stock::movement(&app.data, &body, true),
            "/movements/deductions" => stock::movement(&app.data, &body, false),
            "/orders" => stock::order(&app.data, &body),
            "/audit/period-end" => stock::period_end(&app.data, &body),
            "/end-of-cycle" => stock::cycle(&app.data, &body),
            path if path.starts_with("/reports/") => {
                stock::report(&app.data, path.trim_start_matches("/reports/"), &body)
            }
            _ => Err(store::Error::validation()),
        }
    }))
}

#[tokio::main]
async fn main() {
    let data = PathBuf::from(std::env::var_os("DATA_DIR").unwrap_or_else(|| ".".into()));
    store::recover(&data);
    let app = App {
        data,
        owner: Arc::new(Mutex::new(None)),
    };
    let router = Router::new()
        .route("/health", get(|| async { Json(json!({"status":"ok"})) }))
        .route("/", get(home))
        .route("/customers", get(customers_page).post(customer_create))
        .route(
            "/customers/{code}",
            get(customer_get)
                .patch(customer_amend)
                .delete(customer_delete),
        )
        .route("/customers/{code}/ledger", get(customer_ledger))
        .route("/business-date", get(date_get).put(date_set))
        .route("/pages/{page}", get(navigation))
        .route(
            "/invoices",
            get(|| async { Html(ui::page("Invoices", "")) }).post(invoice_create),
        )
        .route("/invoices/{invoice}", get(invoice_get).patch(invoice_amend))
        .route("/invoices/print", axum::routing::post(invoice_run))
        .route("/invoices/proof", axum::routing::post(invoice_run))
        .route("/invoices/post", axum::routing::post(invoice_run))
        .route(
            "/payments",
            get(|| async { Html(ui::page("Cash", "")) }).post(cash_operation),
        )
        .route("/payments/proof", axum::routing::post(cash_operation))
        .route("/payments/post", axum::routing::post(cash_operation))
        .route(
            "/statements",
            get(|| async { Html(ui::page("Statements", "")) }).post(cash_operation),
        )
        .route(
            "/aged-debtors",
            get(|| async { Html(ui::page("Aged debtors", "")) }).post(cash_operation),
        )
        .route("/items", get(stock_items).post(stock_create))
        .route(
            "/items/",
            get(stock_item_blank)
                .patch(stock_amend_blank)
                .delete(stock_delete_blank),
        )
        .route(
            "/items//renumber",
            axum::routing::post(stock_renumber_blank),
        )
        .route(
            "/items/{key}",
            get(stock_item).patch(stock_amend).delete(stock_delete),
        )
        .route("/items/{key}/renumber", axum::routing::post(stock_renumber))
        .route("/movements/additions", axum::routing::post(stock_operation))
        .route(
            "/movements/deductions",
            axum::routing::post(stock_operation),
        )
        .route("/orders", axum::routing::post(stock_operation))
        .route("/audit", get(stock_audit))
        .route("/audit/period-end", axum::routing::post(stock_operation))
        .route("/reports/{kind}", axum::routing::post(stock_operation))
        .route("/end-of-cycle", axum::routing::post(stock_operation))
        .with_state(app);
    let port = std::env::var("PORT").unwrap_or_else(|_| "8080".into());
    let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}"))
        .await
        .expect("bind PORT");
    axum::serve(listener, router).await.expect("serve HTTP");
}
