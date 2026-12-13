use chrono::NaiveDate;
use sqlx::{FromRow, PgPool};

/// Transaksi investor asing pada satu hari, dalam rupiah.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowBar {
    pub date: NaiveDate,
    pub buy: f64,
    pub sell: f64,
}

/// Menyimpan data satu saham; tanggal yang sudah ada ditimpa. Saham yang tidak dikenal dilewati.
pub async fn upsert(pool: &PgPool, source: &str, ticker: &str, bars: &[FlowBar]) -> sqlx::Result<u64> {
    let tickers = vec![ticker; bars.len()];
    upsert_rows(pool, source, &tickers, &bars.iter().collect::<Vec<_>>()).await
}

pub async fn upsert_many(pool: &PgPool, source: &str, rows: &[(String, FlowBar)]) -> sqlx::Result<u64> {
    let (tickers, bars): (Vec<&str>, Vec<&FlowBar>) = rows.iter().map(|(t, b)| (t.as_str(), b)).unzip();
    upsert_rows(pool, source, &tickers, &bars).await
}

async fn upsert_rows(pool: &PgPool, source: &str, tickers: &[&str], bars: &[&FlowBar]) -> sqlx::Result<u64> {
    // DISTINCT ON: satu file bisa memuat saham dan tanggal yang sama dua kali.
    let result = sqlx::query(
        "INSERT INTO foreign_flows (ticker, date, buy_value, sell_value, source)
         SELECT DISTINCT ON (f.ticker, f.date) f.ticker, f.date, f.buy, f.sell, $5
         FROM UNNEST($1::text[], $2::date[], $3::float8[], $4::float8[]) AS f(ticker, date, buy, sell)
         JOIN stocks s ON s.ticker = f.ticker
         ON CONFLICT (ticker, date) DO UPDATE SET
            buy_value = EXCLUDED.buy_value, sell_value = EXCLUDED.sell_value, source = EXCLUDED.source",
    )
    .bind(tickers)
    .bind(bars.iter().map(|b| b.date).collect::<Vec<_>>())
    .bind(bars.iter().map(|b| b.buy).collect::<Vec<_>>())
    .bind(bars.iter().map(|b| b.sell).collect::<Vec<_>>())
    .bind(source)
    .execute(pool)
    .await?;
    Ok(result.rows_affected())
}

/// (ticker, tanggal, beli bersih asing dalam rupiah)
pub async fn net_many(pool: &PgPool, tickers: &[String]) -> sqlx::Result<Vec<(String, NaiveDate, f64)>> {
    sqlx::query_as(
        "SELECT ticker, date, buy_value - sell_value FROM foreign_flows WHERE ticker = ANY($1) ORDER BY ticker, date",
    )
    .bind(tickers)
    .fetch_all(pool)
    .await
}

pub async fn tickers(pool: &PgPool) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar("SELECT DISTINCT ticker FROM foreign_flows ORDER BY ticker").fetch_all(pool).await
}

/// Rentang harga satu saham dan sejauh mana data asingnya sudah ada.
#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct Coverage {
    pub ticker: String,
    pub first: NaiveDate,
    pub last: NaiveDate,
    pub days: i64,
    pub flow_last: Option<NaiveDate>,
    pub flow_days: i64,
}

/// `limit` saham dengan median nilai transaksi terbesar sepanjang riwayatnya, minimal `min_days` hari.
/// Dinilai dari seluruh riwayat, termasuk saham yang kini nonaktif: memilih yang likuid hari ini saja
/// berarti memilih saham yang ternyata berhasil.
pub async fn most_liquid(pool: &PgPool, min_days: i64, limit: usize) -> sqlx::Result<Vec<Coverage>> {
    sqlx::query_as(
        "SELECT p.ticker, p.first, p.last, p.days, f.last AS flow_last, COALESCE(f.days, 0) AS flow_days
         FROM (SELECT ticker, min(date) AS first, max(date) AS last, count(*) AS days,
                      percentile_cont(0.5) WITHIN GROUP (ORDER BY close * volume) AS value
               FROM daily_prices GROUP BY ticker HAVING count(*) >= $1) p
         LEFT JOIN (SELECT ticker, max(date) AS last, count(*) AS days FROM foreign_flows GROUP BY ticker) f
                ON f.ticker = p.ticker
         ORDER BY p.value DESC, p.ticker LIMIT $2",
    )
    .bind(min_days)
    .bind(limit as i64)
    .fetch_all(pool)
    .await
}
