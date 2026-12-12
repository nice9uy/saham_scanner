//! Login, logout, dan status sesi. Akun dibuat lewat `scripts/create-superuser.sh`, tidak lewat web.

use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use shared::{AuthStatusDto, LoginDto};

use crate::AppState;
use crate::api::scan::NO_DATA;
use crate::auth::{self, SESSION_DAYS};
use crate::db::users;
use crate::error::AppError;

/// Jeda setiap login gagal, supaya menebak password jadi lambat.
const FAIL_DELAY: Duration = Duration::from_millis(700);

async fn status_of(state: &AppState, user: Option<(String, bool)>) -> Result<AuthStatusDto, AppError> {
    let is_superuser = user.as_ref().is_some_and(|u| u.1);
    Ok(AuthStatusDto {
        user: user.map(|u| u.0),
        has_users: users::count(&state.pool).await? > 0,
        auth_enabled: state.config.auth_enabled,
        is_superuser,
    })
}

fn with_cookie(dto: AuthStatusDto, cookie: String) -> Result<Response, AppError> {
    let mut resp = Json(dto).into_response();
    let value = HeaderValue::from_str(&cookie).map_err(|e| AppError::Internal(e.into()))?;
    resp.headers_mut().insert(header::SET_COOKIE, value);
    Ok(resp)
}

pub async fn status(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<AuthStatusDto>, AppError> {
    let user = auth::current_user(&state, &headers).await?.map(|u| (u.username, u.is_superuser));
    Ok(Json(status_of(&state, user).await?))
}

pub async fn login(State(state): State<AppState>, Json(body): Json<LoginDto>) -> Result<Response, AppError> {
    let username = body.username.trim().to_string();
    if let Some(wait) = state.login_limiter.locked(&username) {
        return Err(AppError::TooManyRequests(format!(
            "Terlalu banyak percobaan gagal. Coba lagi dalam {} menit.",
            wait.as_secs().div_ceil(60).max(1)
        )));
    }
    let found = users::find(&state.pool, &username).await?;
    let superuser = match &found {
        Some((id, _)) => users::get(&state.pool, *id).await?.is_some_and(|u| u.1),
        None => false,
    };
    let password = body.password;
    // Hash tetap diperiksa walau nama tidak ada, supaya lama respons tidak membocorkan nama yang valid.
    let (ok, user_id) = tokio::task::spawn_blocking(move || match found {
        Some((id, hash)) => (auth::verify_password(&password, &hash), Some(id)),
        None => {
            let _ = auth::hash_password(&password);
            (false, None)
        }
    })
    .await?;
    let Some(user_id) = user_id.filter(|_| ok) else {
        state.login_limiter.fail(&username);
        tokio::time::sleep(FAIL_DELAY).await;
        return Err(AppError::BadRequest("Nama pengguna atau password salah".into()));
    };
    state.login_limiter.reset(&username);
    let (token, hash) = auth::new_token();
    users::create_session(&state.pool, &hash, user_id, chrono::Utc::now() + chrono::Duration::days(SESSION_DAYS)).await?;
    let _ = users::delete_expired_sessions(&state.pool).await;
    tracing::info!(%username, "login");
    let cookie = auth::cookie(&token, SESSION_DAYS * 86_400, state.config.cookie_secure);
    with_cookie(status_of(&state, Some((username, superuser))).await?, cookie)
}

pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, AppError> {
    if let Some(token) = auth::token_from(&headers) {
        users::delete_session(&state.pool, &auth::token_hash(&token)).await?;
    }
    with_cookie(status_of(&state, None).await?, auth::cookie("", 0, state.config.cookie_secure))
}

/// Server sudah merespons (`prod.sh`); tidak butuh login.
pub async fn health() -> &'static str {
    "ok"
}

/// Data harga sudah dimuat sehingga scan bisa dipakai (`prod.sh`); tidak butuh login.
pub async fn ready(State(state): State<AppState>) -> Result<&'static str, AppError> {
    // Progres dibaca dulu: update selesai setelah cache dimuat, jadi urutan ini tidak bisa
    // salah melaporkan "tidak ada data" tepat saat update berakhir.
    let progress = state.ingest.progress();
    if state.cache.snapshot().is_some() {
        return Ok("ok");
    }
    Err(match progress {
        Some(p) => AppError::Loading(format!("Mengunduh data harga: {}/{} saham", p.done, p.total)),
        None => AppError::Unavailable(NO_DATA.into()),
    })
}
