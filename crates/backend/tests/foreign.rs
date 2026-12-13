mod common;

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use backend::config::{Config, Secret};
use backend::db::foreign::{self as flows, FlowBar};
use backend::foreign::{self, ForeignSource, trial};
use backend::ingest::FetchError;
use chrono::NaiveDate;
use common::*;
use sqlx::PgPool;

#[derive(Default)]
struct FakeForeign {
    responses: HashMap<String, FetchError>,
    calls: Mutex<Vec<String>>,
}

impl FakeForeign {
    fn failing(list: &[(&str, FetchError)]) -> Self {
        Self { responses: list.iter().map(|(t, e)| (t.to_string(), e.clone())).collect(), ..Default::default() }
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

/// Satu baris per hari kalender di rentang yang diminta: beli 3 miliar, jual 1 miliar.
#[async_trait]
impl ForeignSource for FakeForeign {
    fn name(&self) -> &'static str {
        "palsu"
    }

    fn cost(&self, _from: NaiveDate, _to: NaiveDate) -> u32 {
        5
    }

    fn unit(&self) -> &'static str {
        "Zap"
    }

    async fn history(&self, ticker: &str, from: NaiveDate, to: NaiveDate) -> Result<Vec<FlowBar>, FetchError> {
        self.calls.lock().unwrap().push(ticker.to_string());
        match self.responses.get(ticker) {
            Some(e) => Err(e.clone()),
            None => Ok(from.iter_days().take_while(|d| *d <= to).map(|date| FlowBar { date, buy: 3e9, sell: 1e9 }).collect()),
        }
    }
}

/// 300 hari; makin belakang kodenya, makin kecil nilai transaksinya.
async fn seed(pool: &PgPool, tickers: &[&str]) {
    for (i, t) in tickers.iter().enumerate() {
        seed_stock(pool, t, t, &rising_bars(300, 10_000.0 / (i + 1) as f64)).await;
    }
}

async fn fetch(pool: &PgPool, source: &FakeForeign, max: usize) -> foreign::FetchReport {
    foreign::fetch(pool, source, max, Duration::ZERO).await.unwrap()
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn fetches_most_liquid_first_and_never_twice(pool: PgPool) {
    seed(&pool, &["AAAA", "BBBB", "CCCC"]).await;
    seed_stock(&pool, "BARU", "Baru IPO", &rising_bars(30, 90_000.0)).await;

    let source = FakeForeign::default();
    let r = fetch(&pool, &source, 2).await;
    assert_eq!(source.calls(), ["AAAA", "BBBB"], "yang paling likuid; riwayat pendek dilewati");
    assert_eq!((r.fetched, r.failed.len(), r.stopped.is_none()), (2, 0, true));
    assert_eq!(flows::net_many(&pool, &["AAAA".into()]).await.unwrap().len(), 300);

    // Kuota tidak dibayar dua kali: yang sudah ada dilewati, tapi tetap terhitung dalam jatah 2 saham.
    let again = FakeForeign::default();
    assert_eq!((fetch(&pool, &again, 2).await.fetched, again.calls().len()), (0, 0));
    fetch(&pool, &again, 3).await;
    assert_eq!(again.calls(), ["CCCC"]);
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn stops_when_quota_runs_out(pool: PgPool) {
    seed(&pool, &["AAAA", "BBBB", "CCCC", "DDDD"]).await;
    let source = FakeForeign::failing(&[("BBBB", FetchError::NotFound), ("CCCC", FetchError::RateLimited)]);
    let r = fetch(&pool, &source, 10).await;
    assert_eq!(source.calls(), ["AAAA", "BBBB", "CCCC"], "DDDD tidak diminta lagi");
    assert_eq!((r.fetched, r.failed.as_slice()), (1, &["BBBB".to_string()][..]));
    assert!(r.stopped.unwrap().contains("429"));
    assert_eq!(flows::tickers(&pool).await.unwrap(), ["AAAA"], "yang sudah dibayar tetap tersimpan");
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn stops_after_repeated_failures(pool: PgPool) {
    seed(&pool, &["AAAA", "BBBB", "CCCC", "DDDD"]).await;
    let down = || FetchError::Transient("timeout".into());
    let source = FakeForeign::failing(&[("AAAA", down()), ("BBBB", down()), ("CCCC", down())]);
    let r = fetch(&pool, &source, 10).await;
    assert_eq!(source.calls().len(), 3);
    assert!(r.stopped.unwrap().contains("timeout"));
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn import_skips_unknown_tickers(pool: PgPool) {
    seed_stock(&pool, "BBCA", "BCA", &[]).await;
    let csv = "date,code,close,foreign buy,foreign sell\n2026-12-01,BBCA,100,10,5\n2026-12-01,ZZZZ,100,10,5\n";
    assert_eq!(foreign::import(&pool, "a.csv", csv.as_bytes()).await.unwrap(), 1);
    assert_eq!(foreign::import(&pool, "a.csv", csv.as_bytes()).await.unwrap(), 1, "impor ulang menimpa");
    let rows = flows::net_many(&pool, &["BBCA".into(), "ZZZZ".into()]).await.unwrap();
    assert_eq!(rows, [("BBCA".to_string(), NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), 500.0)]);
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn trial_uses_raw_turnover(pool: PgPool) {
    // Nilai transaksi mentah 2.000 × 10 juta = 20 miliar. `adj_close` separuhnya: kalau harga yang
    // disesuaikan yang dipakai, porsi asing 8% akan terbaca 16% dan menjadi sinyal palsu.
    let mut bars = bars_from(vec![2000.0; 300]);
    for b in &mut bars {
        (b.adj_close, b.volume) = (1000.0, 10_000_000);
    }
    seed_stock(&pool, "AAAA", "A", &bars).await;
    let net = |i: usize, share: f64| FlowBar { date: bars[i].date, buy: share * 20e9, sell: 0.0 };
    let flow = |share: f64| (0..300).map(|i| net(i, if i < 150 { 0.0 } else { share })).collect::<Vec<_>>();
    let signals = |t: trial::Trial| t.results[0].result.all[0].stats.count;

    flows::upsert(&pool, "uji", "AAAA", &flow(0.08)).await.unwrap();
    assert_eq!(signals(trial::run(&pool).await.unwrap()), 0);
    flows::upsert(&pool, "uji", "AAAA", &flow(0.12)).await.unwrap();
    assert_eq!(signals(trial::run(&pool).await.unwrap()), 1);
}

#[test]
fn source_follows_the_configuration() {
    let mut c = Config::for_tests("");
    let err = |c: &Config| foreign::source(c).err().map(|e| e.to_string()).unwrap_or_default();
    c.foreign_source = "zapi".into();
    assert!(err(&c).contains("ZAPI_KEY"));
    c.zapi_key = Secret::new("k");
    assert_eq!(foreign::source(&c).unwrap().name(), "zapi");
    c.foreign_source = "Sectors".into();
    assert!(err(&c).contains("SECTORS_KEY"));
    c.sectors_key = Secret::new("k");
    assert_eq!(foreign::source(&c).unwrap().name(), "sectors");
    c.foreign_source = "file".into();
    assert!(err(&c).contains("impor"));
    c.foreign_source = "lain".into();
    assert!(err(&c).contains("FOREIGN_SOURCE"));
}
