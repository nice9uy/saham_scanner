//! Pengelolaan pengguna (tab User di Settings). Semua pengguna bisa mengganti password sendiri;
//! hanya superuser yang bisa melihat semua pengguna, menambah, mereset password, dan menghapus.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use shared::{ChangePasswordDto, CreateUserDto, ResetPasswordDto, UserDto};

use crate::AppState;
use crate::auth::{self, CurrentUser};
use crate::db::users;
use crate::error::{ApiResult, AppError};

fn me(user: Option<Extension<CurrentUser>>) -> Result<CurrentUser, AppError> {
    user.map(|Extension(u)| u)
        .ok_or_else(|| AppError::Unavailable("Login dimatikan (AUTH_ENABLED=0), jadi pengguna tidak bisa dikelola".into()))
}

fn superuser(user: Option<Extension<CurrentUser>>) -> Result<CurrentUser, AppError> {
    let u = me(user)?;
    if u.is_superuser { Ok(u) } else { Err(AppError::Forbidden("Hanya superuser yang bisa mengelola pengguna".into())) }
}

async fn hash(password: String) -> Result<String, AppError> {
    auth::validate_password(&password)?;
    tokio::task::spawn_blocking(move || auth::hash_password(&password)).await?
}

pub async fn list(State(state): State<AppState>, user: Option<Extension<CurrentUser>>) -> ApiResult<Vec<UserDto>> {
    let u = me(user)?;
    let all = users::list(&state.pool).await?;
    Ok(Json(if u.is_superuser { all } else { all.into_iter().filter(|x| x.id == u.id).collect() }))
}

pub async fn create(
    State(state): State<AppState>,
    user: Option<Extension<CurrentUser>>,
    Json(body): Json<CreateUserDto>,
) -> Result<(StatusCode, Json<Vec<UserDto>>), AppError> {
    let admin = superuser(user)?;
    let username = body.username.trim().to_string();
    auth::validate_username(&username)?;
    let hash = hash(body.password).await?;
    users::create_with_role(&state.pool, &username, &hash, body.is_superuser)
        .await?
        .ok_or_else(|| AppError::Conflict(format!("Nama pengguna {username} sudah dipakai")))?;
    tracing::info!(oleh = %admin.username, %username, superuser = body.is_superuser, "pengguna dibuat");
    Ok((StatusCode::CREATED, Json(users::list(&state.pool).await?)))
}

pub async fn reset_password(
    State(state): State<AppState>,
    user: Option<Extension<CurrentUser>>,
    Path(id): Path<i64>,
    Json(body): Json<ResetPasswordDto>,
) -> Result<StatusCode, AppError> {
    let admin = superuser(user)?;
    let hash = hash(body.password).await?;
    // Mereset password sendiri tetap mempertahankan sesi yang sedang dipakai.
    let keep = (id == admin.id).then_some(admin.token_hash.as_str());
    if !users::set_password(&state.pool, id, &hash, keep).await? {
        return Err(AppError::NotFound("Pengguna tidak ditemukan".into()));
    }
    tracing::info!(oleh = %admin.username, id, "password direset");
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete(
    State(state): State<AppState>,
    user: Option<Extension<CurrentUser>>,
    Path(id): Path<i64>,
) -> Result<StatusCode, AppError> {
    let admin = superuser(user)?;
    if id == admin.id {
        return Err(AppError::BadRequest("Tidak bisa menghapus akun sendiri".into()));
    }
    let (name, is_super, _) = users::get(&state.pool, id).await?.ok_or_else(|| AppError::NotFound("Pengguna tidak ditemukan".into()))?;
    if is_super && users::superuser_count(&state.pool).await? <= 1 {
        return Err(AppError::BadRequest("Superuser terakhir tidak bisa dihapus".into()));
    }
    users::delete(&state.pool, id).await?;
    tracing::info!(oleh = %admin.username, pengguna = %name, "pengguna dihapus");
    Ok(StatusCode::NO_CONTENT)
}

/// Ganti password sendiri. Sesi lain dikeluarkan, sesi yang sedang dipakai tetap.
pub async fn change_own_password(
    State(state): State<AppState>,
    user: Option<Extension<CurrentUser>>,
    Json(body): Json<ChangePasswordDto>,
) -> Result<StatusCode, AppError> {
    let u = me(user)?;
    let (_, _, current_hash) = users::get(&state.pool, u.id).await?.ok_or(AppError::Unauthorized)?;
    let current = body.current;
    let ok = tokio::task::spawn_blocking(move || auth::verify_password(&current, &current_hash)).await?;
    if !ok {
        return Err(AppError::BadRequest("Password lama salah".into()));
    }
    let hash = hash(body.new).await?;
    users::set_password(&state.pool, u.id, &hash, Some(&u.token_hash)).await?;
    tracing::info!(pengguna = %u.username, "password diganti");
    Ok(StatusCode::NO_CONTENT)
}
