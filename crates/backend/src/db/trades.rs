//! Transaksi portofolio. `user` kosong hanya saat login dimatikan (AUTH_ENABLED=0).

use chrono::NaiveDate;
use scanner_core::portfolio::{Trade, split_ratio};
use shared::TradeSide;
use sqlx::{FromRow, PgConnection};

use crate::frame::days_since_epoch;

#[derive(FromRow)]
struct TradeRow {
    id: i64,
    ticker: String,
    side: String,
    date: NaiveDate,
    lots: i32,
    price: f64,
    ref_close: f64,
    close_now: Option<f64>,
    adj_now: Option<f64>,
}

impl From<TradeRow> for Trade {
    fn from(r: TradeRow) -> Self {
        let now = r.close_now.unwrap_or(r.ref_close);
        let factor = r.adj_now.map_or(1.0, |a| a / now);
        Trade {
            id: r.id,
            ticker: r.ticker,
            side: if r.side == "sell" { TradeSide::Sell } else { TradeSide::Buy },
            date: days_since_epoch(r.date),
            lots: r.lots,
            price: r.price,
            split: split_ratio(r.ref_close, now),
            dividend_factor: if factor.is_finite() && factor > 0.0 { factor } else { 1.0 },
        }
    }
}

/// Bar harga acuan transaksi.
#[derive(Debug, Clone, Copy, PartialEq, FromRow)]
pub struct RefBar {
    pub date: NaiveDate,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}

/// Mengunci portofolio pengguna sampai transaksi database selesai, supaya dua penjualan yang dikirim
/// bersamaan tidak bisa melebihi jumlah yang dimiliki.
pub async fn lock(conn: &mut PgConnection, user: Option<i64>) -> sqlx::Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('trades', $1))").bind(user.unwrap_or(0)).execute(conn).await?;
    Ok(())
}

pub async fn list(conn: &mut PgConnection, user: Option<i64>) -> sqlx::Result<Vec<Trade>> {
    let rows: Vec<TradeRow> = sqlx::query_as(
        "SELECT t.id, t.ticker, t.side, t.date, t.lots, t.price, t.ref_close, p.close AS close_now, p.adj_close AS adj_now
         FROM trades t LEFT JOIN daily_prices p ON p.ticker = t.ticker AND p.date = t.ref_date
         WHERE t.user_id IS NOT DISTINCT FROM $1 ORDER BY t.date, t.id",
    )
    .bind(user)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(Trade::from).collect())
}

/// Bar terakhir pada atau sebelum `date`, atau bar pertama kalau datanya baru mulai sesudah itu.
pub async fn ref_bar(conn: &mut PgConnection, ticker: &str, date: NaiveDate) -> sqlx::Result<Option<RefBar>> {
    sqlx::query_as(
        "SELECT date, high, low, close FROM daily_prices WHERE ticker = $1 AND close > 0
         ORDER BY date > $2, abs(date - $2) LIMIT 1",
    )
    .bind(ticker)
    .bind(date)
    .fetch_optional(conn)
    .await
}

pub async fn insert(
    conn: &mut PgConnection,
    user: Option<i64>,
    trade: &Trade,
    date: NaiveDate,
    reference: &RefBar,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO trades (user_id, ticker, side, date, lots, price, ref_date, ref_close) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(user)
    .bind(&trade.ticker)
    .bind(if trade.side == TradeSide::Sell { "sell" } else { "buy" })
    .bind(date)
    .bind(trade.lots)
    .bind(trade.price)
    .bind(reference.date)
    .bind(reference.close)
    .execute(conn)
    .await?;
    Ok(())
}

pub async fn delete(conn: &mut PgConnection, user: Option<i64>, id: i64) -> sqlx::Result<bool> {
    let r = sqlx::query("DELETE FROM trades WHERE id = $1 AND user_id IS NOT DISTINCT FROM $2").bind(id).bind(user).execute(conn).await?;
    Ok(r.rows_affected() > 0)
}
