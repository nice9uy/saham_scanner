mod alerts;
mod auth;
pub mod backtest;
mod brief;
pub mod chart;
mod ingest;
mod market;
pub(crate) mod portfolio;
pub(crate) mod scan;
mod scans;
mod server;
mod simulation;
mod strategy;
mod users;
mod stocks;
mod watchlists;

use axum::Router;
use axum::routing::{get, post, put};
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use crate::AppState;
use crate::error::AppError;

async fn api_not_found() -> AppError {
    AppError::NotFound("Endpoint tidak ditemukan".into())
}

pub fn router(state: AppState) -> Router {
    let mut protected = Router::new()
        .route("/stocks", get(stocks::list))
        .route("/stocks/import", post(stocks::import))
        .route("/stocks/{ticker}", get(stocks::detail))
        .route("/stocks/{ticker}/candles", get(stocks::candles))
        .route("/scan", post(scan::run))
        .route("/presets", get(scan::presets))
        .route("/scans", get(scans::list).post(scans::create))
        .route("/scans/{id}", put(scans::update).delete(scans::delete))
        .route("/scans/{id}/follow", put(alerts::follow).delete(alerts::unfollow))
        .route("/alerts", get(alerts::list))
        .route("/alerts/unread", get(alerts::unread))
        .route("/alerts/read", post(alerts::mark_read))
        .route("/watchlists", get(watchlists::list).post(watchlists::create))
        .route("/watchlists/{id}", axum::routing::delete(watchlists::delete))
        .route("/watchlists/{id}/items/{ticker}", post(watchlists::add).delete(watchlists::remove))
        .route("/market/summary", get(market::summary))
        .route("/backtest", get(backtest::run))
        .route("/strategy", post(strategy::run))
        .route("/simulation", post(simulation::run))
        .route("/portfolio", get(portfolio::get))
        .route("/portfolio/trades", post(portfolio::create))
        .route("/portfolio/trades/{id}", axum::routing::delete(portfolio::delete))
        .route("/portfolio/plan/{ticker}", get(portfolio::plan))
        .route("/brief", get(brief::get))
        .route("/server", get(server::get))
        .route("/ingest/run", post(ingest::run))
        .route("/ingest/status", get(ingest::status))
        .route("/ingest/runs/{id}", axum::routing::delete(ingest::delete_run))
        .route("/users", get(users::list).post(users::create))
        .route("/users/me/password", post(users::change_own_password))
        .route("/users/{id}", axum::routing::delete(users::delete))
        .route("/users/{id}/password", put(users::reset_password));
    if state.config.auth_enabled {
        protected = protected.route_layer(axum::middleware::from_fn_with_state(state.clone(), crate::auth::require_login));
    }
    // Login, logout, status sesi, health check, dan kesiapan data tidak butuh login.
    let api = Router::new()
        .route("/auth/status", get(auth::status))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/health", get(auth::health))
        .route("/ready", get(auth::ready))
        .merge(protected)
        .fallback(api_not_found);

    let mut app = Router::new().nest("/api", api);
    if let Some(dir) = &state.config.static_dir {
        // Rute frontend (mis. /scanner) jatuh ke index.html supaya router Leptos yang menangani.
        app = app.fallback_service(ServeDir::new(dir).fallback(ServeFile::new(dir.join("index.html"))));
    }
    app.layer(CorsLayer::permissive()).layer(TraceLayer::new_for_http()).with_state(state)
}
