//! Login: password Argon2, sesi lewat cookie `HttpOnly` berisi token acak. Database hanya
//! menyimpan hash SHA-256 token, jadi isi tabel `sessions` tidak bisa dipakai untuk masuk.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use argon2::password_hash::rand_core::{OsRng, RngCore};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, header};
use axum::middleware::Next;
use axum::response::Response;
use sha2::{Digest, Sha256};

use crate::AppState;
use crate::db::users;
use crate::error::AppError;

pub const COOKIE: &str = "sid";
pub const SESSION_DAYS: i64 = 30;
/// Setelah sekian kali gagal berturut-turut, nama pengguna dikunci sementara.
const MAX_FAILS: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(5 * 60);

pub fn hash_password(password: &str) -> Result<String, AppError> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| AppError::Internal(anyhow::anyhow!("hash password gagal: {e}")))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

/// Token sesi acak (64 karakter hex) beserta hash yang disimpan di database.
pub fn new_token() -> (String, String) {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let hash = token_hash(&token);
    (token, hash)
}

pub fn token_hash(token: &str) -> String {
    Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn token_from(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == COOKIE)
        .map(|(_, v)| v.to_string())
        .filter(|v| v.len() == 64 && v.chars().all(|c| c.is_ascii_hexdigit()))
}

/// `max_age` 0 menghapus cookie. `secure` hanya untuk HTTPS.
pub fn cookie(token: &str, max_age_secs: i64, secure: bool) -> String {
    format!(
        "{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age_secs}{}",
        if secure { "; Secure" } else { "" }
    )
}

pub fn validate_username(name: &str) -> Result<(), AppError> {
    let ok = (3..=32).contains(&name.chars().count())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if ok {
        Ok(())
    } else {
        Err(AppError::BadRequest("Nama pengguna 3–32 karakter: huruf, angka, titik, garis bawah, atau tanda hubung".into()))
    }
}

pub fn validate_password(password: &str) -> Result<(), AppError> {
    if password.chars().count() < 8 {
        return Err(AppError::BadRequest("Password minimal 8 karakter".into()));
    }
    if password.len() > 256 {
        return Err(AppError::BadRequest("Password terlalu panjang".into()));
    }
    Ok(())
}

/// Nama pengguna → (jumlah gagal berturut-turut, terkunci sampai).
type Fails = HashMap<String, (u32, Option<Instant>)>;

/// Penghitung login gagal per nama pengguna (di memori).
#[derive(Clone, Default)]
pub struct LoginLimiter {
    inner: Arc<Mutex<Fails>>,
}

impl LoginLimiter {
    /// Sisa waktu kunci, kalau sedang dikunci.
    pub fn locked(&self, username: &str) -> Option<Duration> {
        let map = self.inner.lock().expect("limiter lock");
        let until = map.get(username)?.1?;
        until.checked_duration_since(Instant::now())
    }

    pub fn fail(&self, username: &str) {
        let mut map = self.inner.lock().expect("limiter lock");
        let entry = map.entry(username.to_string()).or_insert((0, None));
        if entry.1.is_some_and(|u| u <= Instant::now()) {
            *entry = (0, None);
        }
        entry.0 += 1;
        if entry.0 >= MAX_FAILS {
            entry.1 = Some(Instant::now() + LOCKOUT);
        }
    }

    pub fn reset(&self, username: &str) {
        self.inner.lock().expect("limiter lock").remove(username);
    }
}

/// Pengguna yang sedang login, disisipkan ke request oleh [`require_login`].
#[derive(Clone, Debug)]
pub struct CurrentUser {
    pub id: i64,
    pub username: String,
    pub is_superuser: bool,
    /// Hash token sesi yang sedang dipakai (supaya sesi ini tidak ikut dikeluarkan).
    pub token_hash: String,
}

pub async fn current_user(state: &AppState, headers: &HeaderMap) -> Result<Option<CurrentUser>, AppError> {
    let Some(token) = token_from(headers) else { return Ok(None) };
    let hash = token_hash(&token);
    Ok(users::session_user(&state.pool, &hash)
        .await?
        .map(|(id, username, is_superuser)| CurrentUser { id, username, is_superuser, token_hash: hash }))
}

/// Middleware untuk semua endpoint selain `/auth/*`: 401 kalau belum login.
pub async fn require_login(State(state): State<AppState>, mut req: Request, next: Next) -> Result<Response, AppError> {
    let user = current_user(&state, req.headers()).await?.ok_or(AppError::Unauthorized)?;
    req.extensions_mut().insert(user);
    Ok(next.run(req).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_hash_roundtrip() {
        let h = hash_password("rahasia123").unwrap();
        assert!(h.starts_with("$argon2"));
        assert!(verify_password("rahasia123", &h));
        assert!(!verify_password("rahasia124", &h));
        assert!(!verify_password("rahasia123", "bukan-hash"));
    }

    #[test]
    fn tokens_and_cookies() {
        let (t, h) = new_token();
        assert_eq!(t.len(), 64);
        assert_eq!(h, token_hash(&t));
        assert_ne!(new_token().0, t);
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, format!("tema=gelap; {COOKIE}={t}").parse().unwrap());
        assert_eq!(token_from(&headers), Some(t.clone()));
        headers.insert(header::COOKIE, format!("{COOKIE}=pendek").parse().unwrap());
        assert_eq!(token_from(&headers), None);
        assert!(cookie(&t, 60, false).contains("HttpOnly; SameSite=Strict; Max-Age=60"));
        assert!(cookie(&t, 60, true).ends_with("; Secure"));
    }

    #[test]
    fn validation_and_lockout() {
        assert!(validate_username("nice9uy").is_ok());
        assert!(validate_username("ab").is_err());
        assert!(validate_username("nama spasi").is_err());
        assert!(validate_password("1234567").is_err());
        assert!(validate_password("12345678").is_ok());

        let l = LoginLimiter::default();
        for _ in 0..MAX_FAILS - 1 {
            l.fail("budi");
        }
        assert!(l.locked("budi").is_none());
        l.fail("budi");
        assert!(l.locked("budi").is_some());
        assert!(l.locked("ani").is_none(), "pengguna lain tidak ikut terkunci");
        l.reset("budi");
        assert!(l.locked("budi").is_none());
    }
}
