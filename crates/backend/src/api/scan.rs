use std::collections::HashSet;

use axum::Json;
use axum::extract::State;
use shared::{PresetDto, ScanRequest, ScanResultDto};

use crate::AppState;
use crate::db::watchlists;
use crate::error::{ApiResult, AppError};

pub const NO_DATA: &str = "Data belum tersedia, jalankan update data";

/// Isi `universe.watchlist_id`; `None` = tidak dibatasi watchlist.
pub async fn watchlist_tickers(state: &AppState, req: &ScanRequest) -> Result<Option<HashSet<String>>, AppError> {
    let Some(id) = req.universe.watchlist_id else { return Ok(None) };
    let tickers = watchlists::tickers(&state.pool, id).await?;
    Ok(Some(tickers.ok_or_else(|| AppError::NotFound("Watchlist tidak ditemukan".into()))?.into_iter().collect()))
}

pub async fn run(State(state): State<AppState>, Json(req): Json<ScanRequest>) -> ApiResult<ScanResultDto> {
    let data = state.cache.snapshot().ok_or_else(|| AppError::Unavailable(NO_DATA.into()))?;
    let allowed = watchlist_tickers(&state, &req).await?;
    let result = tokio::task::spawn_blocking(move || {
        scanner_core::run_scan_annotated(&data.prices, &data.meta, &req, allowed.as_ref(), Some(&data.annotations))
    })
    .await??;
    Ok(Json(result))
}

pub async fn presets() -> Json<Vec<PresetDto>> {
    Json(scanner_core::presets())
}
