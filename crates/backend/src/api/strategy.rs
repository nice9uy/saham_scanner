//! Uji historis aturan Scanner buatan pengguna (halaman Uji Strategi).

use axum::Json;
use axum::extract::State;
use scanner_core::Strategy;
use shared::{ScanRequest, StrategyDto};
use tokio::sync::Mutex;

use super::backtest::over_history;
use super::scan::watchlist_tickers;
use crate::AppState;
use crate::db::{index_prices, stocks};
use crate::error::{ApiResult, AppError};

/// Perhitungannya membaca seluruh riwayat harga, jadi hanya satu yang berjalan dalam satu waktu.
static RUNNING: Mutex<()> = Mutex::const_new(());

pub async fn run(State(state): State<AppState>, Json(req): Json<ScanRequest>) -> ApiResult<StrategyDto> {
    let allowed = watchlist_tickers(&state, &req).await?;
    let market = index_prices::market_regime(&state.pool).await?;
    let strategy = Strategy::new(req, market, stocks::meta_map(&state.pool).await?, allowed)?;

    let _running = RUNNING.lock().await;
    let started = std::time::Instant::now();
    let dto = tokio::task::spawn_blocking({
        let strategy = over_history(&state, strategy, Strategy::add).await?;
        move || strategy.finish()
    })
    .await?;
    tracing::info!(saham = dto.tickers, milidetik = started.elapsed().as_millis() as u64, "uji strategi selesai");
    if dto.tickers == 0 {
        return Err(AppError::Unavailable(
            "Tidak ada saham yang lolos filter dengan riwayat harga cukup (lebih dari 200 hari)".into(),
        ));
    }
    Ok(Json(dto))
}
