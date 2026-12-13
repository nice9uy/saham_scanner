//! Peringatan, scan yang diikuti, dan status posisi terakhir. `user` kosong hanya saat login dimatikan
//! (AUTH_ENABLED=0).

use std::collections::HashMap;

use chrono::NaiveDate;
use shared::{AlertDto, AlertKind, ScanRequest};
use sqlx::types::Json;
use sqlx::{FromRow, PgPool};

/// Peringatan yang lebih lama dari ini dihapus saat pemeriksaan berikutnya.
pub const KEEP_DAYS: i32 = 90;
/// Jumlah peringatan terbaru yang ditampilkan.
pub const LIST_LIMIT: i64 = 200;

pub fn kind_str(kind: AlertKind) -> &'static str {
    match kind {
        AlertKind::Scan => "scan",
        AlertKind::Exit => "exit",
        AlertKind::Warn => "warn",
    }
}

fn parse_kind(s: &str) -> AlertKind {
    match s {
        "exit" => AlertKind::Exit,
        "warn" => AlertKind::Warn,
        _ => AlertKind::Scan,
    }
}

/// Mengikuti scan; `false` kalau scan tidak ada.
pub async fn follow(pool: &PgPool, user: Option<i64>, scan_id: i64) -> sqlx::Result<bool> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM saved_scans WHERE id = $1)").bind(scan_id).fetch_one(pool).await?;
    if exists {
        sqlx::query(
            "INSERT INTO scan_follows (user_id, scan_id) VALUES ($1, $2)
             ON CONFLICT ((COALESCE(user_id, 0)), scan_id) DO NOTHING",
        )
        .bind(user)
        .bind(scan_id)
        .execute(pool)
        .await?;
    }
    Ok(exists)
}

pub async fn unfollow(pool: &PgPool, user: Option<i64>, scan_id: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM scan_follows WHERE user_id IS NOT DISTINCT FROM $1 AND scan_id = $2")
        .bind(user)
        .bind(scan_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn followed(pool: &PgPool, user: Option<i64>) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar("SELECT scan_id FROM scan_follows WHERE user_id IS NOT DISTINCT FROM $1 ORDER BY scan_id")
        .bind(user)
        .fetch_all(pool)
        .await
}

#[derive(FromRow)]
pub struct ScanMatches {
    pub id: i64,
    pub name: String,
    pub rules: Json<ScanRequest>,
    /// Hasil pada pemeriksaan sebelumnya; `None` kalau belum ada pembanding.
    pub matches: Option<Vec<String>>,
    /// Akun yang mengikuti scan ini.
    pub followers: Vec<Option<i64>>,
}

pub async fn scans(pool: &PgPool) -> sqlx::Result<Vec<ScanMatches>> {
    sqlx::query_as(
        "SELECT s.id, s.name, s.rules, s.matches,
                COALESCE(array_agg(f.user_id) FILTER (WHERE f.scan_id IS NOT NULL), '{}') AS followers
         FROM saved_scans s LEFT JOIN scan_follows f ON f.scan_id = s.id
         GROUP BY s.id ORDER BY s.id",
    )
    .fetch_all(pool)
    .await
}

pub async fn set_matches(pool: &PgPool, scan_id: i64, matches: &[String]) -> sqlx::Result<()> {
    sqlx::query("UPDATE saved_scans SET matches = $2 WHERE id = $1").bind(scan_id).bind(matches).execute(pool).await?;
    Ok(())
}

/// Akun yang punya transaksi portofolio.
pub async fn portfolio_users(pool: &PgPool) -> sqlx::Result<Vec<Option<i64>>> {
    sqlx::query_scalar("SELECT DISTINCT user_id FROM trades").fetch_all(pool).await
}

pub async fn position_states(pool: &PgPool, user: Option<i64>) -> sqlx::Result<HashMap<String, String>> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT ticker, status FROM position_states WHERE user_id IS NOT DISTINCT FROM $1")
            .bind(user)
            .fetch_all(pool)
            .await?;
    Ok(rows.into_iter().collect())
}

/// Mengganti seluruh status posisi akun; posisi yang sudah dijual habis ikut terhapus.
pub async fn replace_position_states(pool: &PgPool, user: Option<i64>, states: &[(String, &str)]) -> sqlx::Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM position_states WHERE user_id IS NOT DISTINCT FROM $1").bind(user).execute(&mut *tx).await?;
    for (ticker, status) in states {
        sqlx::query("INSERT INTO position_states (user_id, ticker, status) VALUES ($1, $2, $3)")
            .bind(user)
            .bind(ticker)
            .bind(*status)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

pub struct NewAlert<'a> {
    pub user: Option<i64>,
    pub date: NaiveDate,
    pub kind: AlertKind,
    pub title: &'a str,
    pub message: &'a str,
    pub tickers: &'a [String],
}

pub async fn insert(pool: &PgPool, a: &NewAlert<'_>) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO alerts (user_id, date, kind, title, message, tickers) VALUES ($1, $2, $3, $4, $5, $6)")
        .bind(a.user)
        .bind(a.date)
        .bind(kind_str(a.kind))
        .bind(a.title)
        .bind(a.message)
        .bind(a.tickers)
        .execute(pool)
        .await?;
    Ok(())
}

#[derive(FromRow)]
struct AlertRow {
    id: i64,
    date: NaiveDate,
    kind: String,
    title: String,
    message: String,
    tickers: Vec<String>,
    read: bool,
}

pub async fn list(pool: &PgPool, user: Option<i64>) -> sqlx::Result<Vec<AlertDto>> {
    let rows: Vec<AlertRow> = sqlx::query_as(
        "SELECT id, date, kind, title, message, tickers, read_at IS NOT NULL AS read FROM alerts
         WHERE user_id IS NOT DISTINCT FROM $1 ORDER BY id DESC LIMIT $2",
    )
    .bind(user)
    .bind(LIST_LIMIT)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| AlertDto {
            id: r.id,
            date: r.date.to_string(),
            kind: parse_kind(&r.kind),
            title: r.title,
            message: r.message,
            tickers: r.tickers,
            read: r.read,
        })
        .collect())
}

pub async fn unread(pool: &PgPool, user: Option<i64>) -> sqlx::Result<u64> {
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM alerts WHERE user_id IS NOT DISTINCT FROM $1 AND read_at IS NULL")
        .bind(user)
        .fetch_one(pool)
        .await?;
    Ok(n as u64)
}

pub async fn mark_read(pool: &PgPool, user: Option<i64>) -> sqlx::Result<()> {
    sqlx::query("UPDATE alerts SET read_at = now() WHERE user_id IS NOT DISTINCT FROM $1 AND read_at IS NULL")
        .bind(user)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn prune(pool: &PgPool) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM alerts WHERE created_at < now() - make_interval(days => $1)").bind(KEEP_DAYS).execute(pool).await?;
    Ok(())
}
