use axum::extract::{Path, State};
use axum::{Extension, Json};
use axum::http::StatusCode;
use shared::IngestStatusDto;

use crate::AppState;
use crate::db::ingest_runs;
use crate::error::{ApiResult, AppError};

const HISTORY: i64 = 20;

async fn current(state: &AppState) -> Result<IngestStatusDto, AppError> {
    Ok(IngestStatusDto {
        current: state.ingest.progress(),
        history: ingest_runs::recent(&state.pool, HISTORY).await?,
        live: state.config.live_enabled.then(|| state.live.status()),
    })
}

pub async fn status(State(state): State<AppState>) -> ApiResult<IngestStatusDto> {
    Ok(Json(current(&state).await?))
}

/// Memulai update di background; 202 dengan status terkini, atau 409 kalau sedang berjalan.
pub async fn run(State(state): State<AppState>) -> Result<(StatusCode, Json<IngestStatusDto>), AppError> {
    crate::ingest::trigger(&state, "manual")?;
    Ok((StatusCode::ACCEPTED, Json(current(&state).await?)))
}

/// Menghapus satu catatan riwayat update (data harga tidak ikut terhapus). Kalau login aktif,
/// hanya superuser.
pub async fn delete_run(
    State(state): State<AppState>,
    user: Option<Extension<crate::auth::CurrentUser>>,
    Path(id): Path<i64>,
) -> Result<StatusCode, AppError> {
    if user.as_ref().is_some_and(|Extension(u)| !u.is_superuser) {
        return Err(AppError::Forbidden("Hanya superuser yang bisa menghapus riwayat update".into()));
    }
    match ingest_runs::delete_finished(&state.pool, id).await? {
        None => Err(AppError::NotFound("Riwayat update tidak ditemukan".into())),
        Some(false) => Err(AppError::Conflict("Update ini masih berjalan".into())),
        Some(true) => Ok(StatusCode::NO_CONTENT),
    }
}
