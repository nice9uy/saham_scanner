//! Peringatan dan scan yang diikuti. Setiap akun hanya melihat miliknya sendiri.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use shared::{AlertsDto, UnreadDto};

use crate::AppState;
use crate::auth::CurrentUser;
use crate::db::alerts;
use crate::error::{ApiResult, AppError};

/// `None` hanya saat login dimatikan; selain itu middleware selalu menyisipkan penggunanya.
type User = Option<Extension<CurrentUser>>;

fn user_id(user: &User) -> Option<i64> {
    user.as_ref().map(|Extension(u)| u.id)
}

pub async fn list(State(state): State<AppState>, user: User) -> ApiResult<AlertsDto> {
    let user = user_id(&user);
    Ok(Json(AlertsDto {
        alerts: alerts::list(&state.pool, user).await?,
        unread: alerts::unread(&state.pool, user).await?,
        followed: alerts::followed(&state.pool, user).await?,
    }))
}

pub async fn unread(State(state): State<AppState>, user: User) -> ApiResult<UnreadDto> {
    Ok(Json(UnreadDto { unread: alerts::unread(&state.pool, user_id(&user)).await? }))
}

pub async fn mark_read(State(state): State<AppState>, user: User) -> Result<StatusCode, AppError> {
    alerts::mark_read(&state.pool, user_id(&user)).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn follow(State(state): State<AppState>, user: User, Path(id): Path<i64>) -> Result<StatusCode, AppError> {
    if alerts::follow(&state.pool, user_id(&user), id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(AppError::NotFound("Scan tidak ditemukan".into()))
    }
}

pub async fn unfollow(State(state): State<AppState>, user: User, Path(id): Path<i64>) -> Result<StatusCode, AppError> {
    alerts::unfollow(&state.pool, user_id(&user), id).await?;
    Ok(StatusCode::NO_CONTENT)
}
