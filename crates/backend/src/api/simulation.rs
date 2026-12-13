//! Simulasi Modal: aturan Scanner dijalankan dengan modal dan jumlah posisi terbatas.

use axum::Json;
use axum::extract::State;
use scanner_core::simulation::Simulation;
use shared::{SimulationDto, SimulationRequest};
use tokio::sync::Mutex;

use super::backtest::over_history;
use super::scan::watchlist_tickers;
use crate::AppState;
use crate::db::{index_prices, stocks};
use crate::error::{ApiResult, AppError};
use crate::frame::days_since_epoch;

/// Perhitungannya membaca seluruh riwayat harga, jadi hanya satu yang berjalan dalam satu waktu.
static RUNNING: Mutex<()> = Mutex::const_new(());

pub async fn run(State(state): State<AppState>, Json(req): Json<SimulationRequest>) -> ApiResult<SimulationDto> {
    let allowed = watchlist_tickers(&state, &req.rules).await?;
    let market = index_prices::market_regime(&state.pool).await?;
    let sim = Simulation::new(req, market, stocks::meta_map(&state.pool).await?, allowed)?;
    let ihsg: Vec<(i32, f64)> = index_prices::closes(&state.pool, index_prices::IHSG)
        .await?
        .into_iter()
        .map(|(d, c)| (days_since_epoch(d), c))
        .collect();

    let _running = RUNNING.lock().await;
    let started = std::time::Instant::now();
    let dto = tokio::task::spawn_blocking({
        let sim = over_history(&state, sim, Simulation::add).await?;
        move || sim.finish(&ihsg)
    })
    .await?;
    tracing::info!(transaksi = dto.trades.len(), milidetik = started.elapsed().as_millis() as u64, "simulasi modal selesai");
    if dto.curve.is_empty() {
        return Err(AppError::Unavailable(
            "Tidak ada saham yang lolos filter dengan riwayat harga cukup (lebih dari 200 hari)".into(),
        ));
    }
    Ok(Json(dto))
}
