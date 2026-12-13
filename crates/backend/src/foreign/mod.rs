//! Data transaksi investor asing. Sumbernya bisa dipilih: Zapi, Sectors, atau file Ringkasan Saham
//! yang diunduh sendiri dari situs IDX (situs itu memblokir akses otomatis).

pub mod file;
pub mod sectors;
pub mod trial;
pub mod zapi;

use std::time::Duration;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use chrono::{Days, NaiveDate};
use reqwest::{RequestBuilder, StatusCode};
use sqlx::PgPool;

use crate::config::{Config, Secret};
use crate::db::foreign::{self as flows, Coverage, FlowBar};
use crate::ingest::FetchError;

/// Saham dengan riwayat lebih pendek dari ini (sekitar satu tahun) tidak diambil.
const MIN_DAYS: i64 = 250;
/// Data asing dianggap masih baru kalau tertinggal paling lama sekian hari dari data harga.
const FRESH_DAYS: u64 = 7;
/// Gangguan sebanyak ini berturut-turut menghentikan pengambilan, supaya kuota tidak terbuang.
const MAX_FAILURES: usize = 3;

#[async_trait]
pub trait ForeignSource: Send + Sync {
    fn name(&self) -> &'static str;

    /// Biaya mengambil satu saham pada rentang ini, dalam `unit`.
    fn cost(&self, from: NaiveDate, to: NaiveDate) -> u32;

    fn unit(&self) -> &'static str;

    /// Transaksi asing harian satu saham, urut dari tanggal terlama.
    async fn history(&self, ticker: &str, from: NaiveDate, to: NaiveDate) -> Result<Vec<FlowBar>, FetchError>;
}

/// Sumber otomatis yang dipilih lewat `FOREIGN_SOURCE`.
pub fn source(config: &Config) -> Result<Box<dyn ForeignSource>> {
    let client = || reqwest::Client::builder().timeout(Duration::from_secs(60)).build();
    let key = |key: &Option<Secret>, name: &str| key.clone().with_context(|| format!("{name} belum diisi di .env"));
    Ok(match config.foreign_source.trim().to_lowercase().as_str() {
        "zapi" => Box::new(zapi::Zapi::new(client()?, key(&config.zapi_key, "ZAPI_KEY")?)),
        "sectors" => Box::new(sectors::Sectors::new(client()?, key(&config.sectors_key, "SECTORS_KEY")?)),
        "file" => bail!("FOREIGN_SOURCE=file: data tidak diambil otomatis, hanya lewat impor file dari IDX"),
        other => bail!("FOREIGN_SOURCE tidak dikenal: {other:?}. Pilihan: zapi, sectors, file"),
    })
}

/// Isi respons dengan kunci API di `header`. Pesan error dari penyedia ikut ditampilkan (kunci disamarkan).
async fn get(request: RequestBuilder, header: &str, key: &Secret) -> Result<String, FetchError> {
    let resp = request.header(header, key.expose()).send().await.map_err(|e| FetchError::Transient(e.to_string()))?;
    let status = resp.status();
    let body = resp.text().await.map_err(|e| FetchError::Transient(e.to_string()))?;
    match status {
        s if s.is_success() => Ok(body),
        StatusCode::NOT_FOUND => Err(FetchError::NotFound),
        StatusCode::TOO_MANY_REQUESTS => Err(FetchError::RateLimited),
        s if s.is_server_error() => Err(FetchError::Transient(format!("HTTP {s}"))),
        s => {
            let detail: String = body.replace(key.expose(), "***").chars().take(200).collect();
            Err(FetchError::Invalid(format!("HTTP {s}: {detail}")))
        }
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct FetchReport {
    pub fetched: usize,
    /// Saham yang gagal diambil dan dilewati.
    pub failed: Vec<String>,
    /// Alasan berhenti sebelum selesai, misalnya kuota habis.
    pub stopped: Option<String>,
}

/// Tanggal awal yang masih perlu diambil; `None` kalau datanya sudah lengkap.
fn missing_from(c: &Coverage) -> Option<NaiveDate> {
    match c.flow_last {
        // Riwayatnya sudah ada (sebagian sumber tidak mencatat hari tanpa transaksi asing).
        Some(last) if c.flow_days * 2 >= c.days => (last + Days::new(FRESH_DAYS) < c.last).then(|| last + Days::new(1)),
        _ => Some(c.first),
    }
}

/// Saham yang datanya belum lengkap di antara `max` saham paling likuid, dengan tanggal awalnya.
pub async fn plan(pool: &PgPool, max: usize) -> Result<Vec<(Coverage, NaiveDate)>> {
    let stocks = flows::most_liquid(pool, MIN_DAYS, max).await?;
    Ok(stocks.into_iter().filter_map(|c| missing_from(&c).map(|from| (c, from))).collect())
}

/// Mengambil riwayat `max` saham paling likuid. Setiap saham langsung disimpan, jadi kuota yang sudah
/// terpakai tidak hilang kalau berhenti di tengah jalan.
pub async fn fetch(pool: &PgPool, source: &dyn ForeignSource, max: usize, gap: Duration) -> Result<FetchReport> {
    let mut report = FetchReport::default();
    let mut failures = 0;
    for (i, (stock, from)) in plan(pool, max).await?.into_iter().enumerate() {
        if i > 0 {
            tokio::time::sleep(gap).await;
        }
        match source.history(&stock.ticker, from, stock.last).await {
            Ok(bars) => {
                flows::upsert(pool, source.name(), &stock.ticker, &bars).await?;
                report.fetched += 1;
                failures = 0;
                tracing::info!(saham = stock.ticker, hari = bars.len(), "data asing tersimpan");
            }
            Err(e) => {
                tracing::warn!(saham = stock.ticker, "data asing gagal diambil: {e}");
                failures += usize::from(matches!(e, FetchError::Transient(_)));
                let fatal = matches!(e, FetchError::RateLimited | FetchError::Invalid(_)) || failures >= MAX_FAILURES;
                if fatal {
                    report.stopped = Some(e.to_string());
                    break;
                }
                report.failed.push(stock.ticker);
            }
        }
    }
    Ok(report)
}

/// Menyimpan satu file Ringkasan Saham dari IDX. Mengembalikan jumlah baris yang tersimpan.
pub async fn import(pool: &PgPool, name: &str, data: &[u8]) -> Result<u64> {
    let rows = file::parse(name, data)?;
    Ok(flows::upsert_many(pool, "file", &rows).await?)
}
