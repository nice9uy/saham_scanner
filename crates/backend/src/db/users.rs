use chrono::{DateTime, Utc};
use sqlx::PgPool;

pub async fn count(pool: &PgPool) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT count(*) FROM users").fetch_one(pool).await
}

/// `None` kalau nama sudah dipakai.
pub async fn create(pool: &PgPool, username: &str, password_hash: &str) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(
        "INSERT INTO users (username, password_hash) VALUES ($1, $2) ON CONFLICT (username) DO NOTHING RETURNING id",
    )
    .bind(username)
    .bind(password_hash)
    .fetch_optional(pool)
    .await
}

/// `(id, password_hash)`
pub async fn find(pool: &PgPool, username: &str) -> sqlx::Result<Option<(i64, String)>> {
    sqlx::query_as("SELECT id, password_hash FROM users WHERE username = $1").bind(username).fetch_optional(pool).await
}

pub async fn create_session(pool: &PgPool, token_hash: &str, user_id: i64, expires_at: DateTime<Utc>) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO sessions (token_hash, user_id, expires_at) VALUES ($1, $2, $3)")
        .bind(token_hash)
        .bind(user_id)
        .bind(expires_at)
        .execute(pool)
        .await?;
    Ok(())
}

/// `(id, nama, superuser)` pemilik sesi yang masih berlaku.
pub async fn session_user(pool: &PgPool, token_hash: &str) -> sqlx::Result<Option<(i64, String, bool)>> {
    sqlx::query_as(
        "SELECT u.id, u.username, u.is_superuser FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = $1 AND s.expires_at > now()",
    )
    .bind(token_hash)
    .fetch_optional(pool)
    .await
}

pub async fn delete_session(pool: &PgPool, token_hash: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM sessions WHERE token_hash = $1").bind(token_hash).execute(pool).await?;
    Ok(())
}

pub async fn delete_expired_sessions(pool: &PgPool) -> sqlx::Result<u64> {
    Ok(sqlx::query("DELETE FROM sessions WHERE expires_at <= now()").execute(pool).await?.rows_affected())
}

/// Membuat superuser, atau mengganti password dan menjadikannya superuser kalau nama sudah ada.
/// Semua sesi pengguna itu dihapus supaya password lama tidak bisa dipakai lagi.
/// Mengembalikan `true` kalau akun baru dibuat.
pub async fn upsert_superuser(pool: &PgPool, username: &str, password_hash: &str) -> sqlx::Result<bool> {
    let mut tx = pool.begin().await?;
    let (id, inserted): (i64, bool) = sqlx::query_as(
        "INSERT INTO users (username, password_hash, is_superuser) VALUES ($1, $2, true)
         ON CONFLICT (username) DO UPDATE SET password_hash = EXCLUDED.password_hash, is_superuser = true
         RETURNING id, (xmax = 0)",
    )
    .bind(username)
    .bind(password_hash)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM sessions WHERE user_id = $1").bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(inserted)
}

pub async fn list(pool: &PgPool) -> sqlx::Result<Vec<shared::UserDto>> {
    let rows: Vec<(i64, String, bool, DateTime<Utc>, i64)> = sqlx::query_as(
        "SELECT u.id, u.username, u.is_superuser, u.created_at,
                (SELECT count(*) FROM sessions s WHERE s.user_id = u.id AND s.expires_at > now())
         FROM users u ORDER BY u.is_superuser DESC, u.username",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, username, is_superuser, created_at, sessions)| shared::UserDto {
            id,
            username,
            is_superuser,
            created_at: created_at.to_rfc3339(),
            sessions,
        })
        .collect())
}

/// `None` kalau nama sudah dipakai.
pub async fn create_with_role(pool: &PgPool, username: &str, password_hash: &str, superuser: bool) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(
        "INSERT INTO users (username, password_hash, is_superuser) VALUES ($1, $2, $3)
         ON CONFLICT (username) DO NOTHING RETURNING id",
    )
    .bind(username)
    .bind(password_hash)
    .bind(superuser)
    .fetch_optional(pool)
    .await
}

/// `(nama, superuser, password_hash)`
pub async fn get(pool: &PgPool, id: i64) -> sqlx::Result<Option<(String, bool, String)>> {
    sqlx::query_as("SELECT username, is_superuser, password_hash FROM users WHERE id = $1").bind(id).fetch_optional(pool).await
}

pub async fn superuser_count(pool: &PgPool) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT count(*) FROM users WHERE is_superuser").fetch_one(pool).await
}

/// Mengganti password lalu mengeluarkan semua sesi pengguna itu, kecuali `keep_token_hash`.
pub async fn set_password(pool: &PgPool, id: i64, password_hash: &str, keep_token_hash: Option<&str>) -> sqlx::Result<bool> {
    let mut tx = pool.begin().await?;
    let n = sqlx::query("UPDATE users SET password_hash = $2 WHERE id = $1")
        .bind(id)
        .bind(password_hash)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND token_hash IS DISTINCT FROM $2")
        .bind(id)
        .bind(keep_token_hash)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(n > 0)
}

pub async fn delete(pool: &PgPool, id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("DELETE FROM users WHERE id = $1").bind(id).execute(pool).await?.rows_affected() > 0)
}
