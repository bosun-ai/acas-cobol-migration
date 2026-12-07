//! ACAS Sales Ledger HTTP application.
mod cash;
mod cash_print;
mod customers;
mod debtors;
pub mod defaults;
mod invoice_print;
mod invoices;
mod runtime;
mod stock;
mod stock_print;
mod web;

use axum::{Router, routing::get};
use runtime::AppState;
use std::{path::PathBuf, sync::Arc};

#[tokio::main]
async fn main() {
    let data = PathBuf::from(std::env::var("DATA_DIR").unwrap_or_else(|_| ".".into()));
    runtime::recover(&data);
    let state = Arc::new(AppState::new(data));
    let app = Router::new()
        .route("/health", get(|| async { "OK" }))
        .route("/", get(web::home))
        .route("/customers", get(web::customers).post(customers::create))
        .route(
            "/customers/{code}",
            get(customers::get)
                .patch(customers::amend)
                .delete(customers::delete),
        )
        .route("/customers/{code}/ledger", get(customers::ledger))
        .route("/invoices", get(web::invoices).post(invoices::create))
        .route(
            "/invoices/{invoice}",
            get(invoices::get).patch(invoices::amend),
        )
        .route("/invoices/print", axum::routing::post(invoices::print))
        .route("/invoices/proof", axum::routing::post(invoices::proof))
        .route("/invoices/post", axum::routing::post(invoices::post))
        .route("/invoice-runs", get(web::invoice_runs))
        .route("/payments", get(web::cash).post(cash::enter))
        .route("/payments/proof", axum::routing::post(cash::proof))
        .route("/payments/post", axum::routing::post(cash::post))
        .route(
            "/statements",
            get(web::statements).post(debtors::statements),
        )
        .route("/aged-debtors", get(web::aged_debtors).post(debtors::aged))
        .route("/stock", get(web::stock))
        .route("/items", get(stock::list).post(stock::create))
        .route(
            "/items/{key}",
            get(stock::get).patch(stock::amend).delete(stock::delete),
        )
        .route(
            "/items/{key}/renumber",
            axum::routing::post(stock::renumber),
        )
        .route("/movements/additions", axum::routing::post(stock::addition))
        .route(
            "/movements/deductions",
            axum::routing::post(stock::deduction),
        )
        .route("/orders", axum::routing::post(stock::order))
        .route("/audit", get(stock::audit))
        .route("/audit/period-end", axum::routing::post(stock::period_end))
        .route("/reports/{kind}", axum::routing::post(stock::report))
        .route("/end-of-cycle", axum::routing::post(stock::cycle))
        .route(
            "/business-date",
            get(stock::business_date).put(stock::set_business_date),
        )
        .layer(axum::middleware::map_response(runtime::normalize_rejection))
        .with_state(state);
    let port = std::env::var("PORT").unwrap_or_else(|_| "8080".into());
    let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}"))
        .await
        .expect("listen on PORT");
    axum::serve(listener, app).await.expect("serve HTTP");
}
