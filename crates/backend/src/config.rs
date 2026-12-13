use std::env;
use std::fmt;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};

pub const DEFAULT_DATABASE_URL: &str = "postgres://scanner:scanner@localhost:5440/scanner";

/// Kunci API. Isinya tidak pernah ikut tercetak ke log atau pesan error.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    /// `None` kalau kosong.
    pub fn new(value: &str) -> Option<Self> {
        let value = value.trim();
        (!value.is_empty()).then(|| Self(value.to_string()))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: String,
    pub bind_addr: String,
    /// Jam:menit WIB untuk update otomatis (Senin–Jumat).
    pub ingest_at: (u32, u32),
    pub ingest_concurrency: usize,
    pub backfill_years: u32,
    /// Jumlah bar terakhir per saham yang dimuat ke cache scan.
    pub cache_bars: usize,
    /// Update intraday saham likuid dan watchlist selama jam bursa.
    pub live_enabled: bool,
    /// Jeda antar request intraday (detik, 100 saham per request). Satu request dalam satu waktu.
    pub live_gap_secs: u64,
    /// Jarak minimum antar awal putaran intraday (menit).
    pub live_interval_min: u64,
    /// Semua endpoint selain login wajib login.
    pub auth_enabled: bool,
    /// Cookie sesi hanya dikirim lewat HTTPS. Aktifkan kalau aplikasi dibuka lewat HTTPS.
    pub cookie_secure: bool,
    /// Direktori hasil `trunk build`; `None` kalau belum ada `index.html`.
    pub static_dir: Option<PathBuf>,
    pub seed_csv: PathBuf,
    /// Sumber data dana asing: `zapi`, `sectors`, atau `file` (hanya impor manual).
    pub foreign_source: String,
    pub zapi_key: Option<Secret>,
    pub sectors_key: Option<Secret>,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        // Variabel kosong (mis. `${INGEST_AT}` yang tidak di-set di compose) dianggap tidak ada.
        let var = |key: &str, default: &str| {
            env::var(key).ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| default.to_string())
        };
        let num = |key: &str, default: &str| -> Result<u64> {
            var(key, default).parse().with_context(|| format!("{key} harus berupa angka"))
        };
        Ok(Self {
            database_url: var("DATABASE_URL", DEFAULT_DATABASE_URL),
            bind_addr: var("BIND_ADDR", "0.0.0.0:3000"),
            ingest_at: parse_hhmm(&var("INGEST_AT", "17:00"))?,
            ingest_concurrency: num("INGEST_CONCURRENCY", "4")?.max(1) as usize,
            backfill_years: num("BACKFILL_YEARS", "5")?.max(1) as u32,
            cache_bars: num("CACHE_BARS", "300")?.max(260) as usize,
            live_enabled: !matches!(var("LIVE_UPDATE", "1").trim(), "0" | "false" | "off"),
            auth_enabled: !matches!(var("AUTH_ENABLED", "1").trim(), "0" | "false" | "off"),
            cookie_secure: matches!(var("COOKIE_SECURE", "0").trim(), "1" | "true" | "on"),
            live_gap_secs: num("LIVE_GAP_SECS", "3")?.max(1),
            live_interval_min: num("LIVE_INTERVAL_MIN", "2")?.max(1),
            static_dir: Some(PathBuf::from(var("STATIC_DIR", "crates/frontend/dist")))
                .filter(|dir| dir.join("index.html").exists()),
            seed_csv: PathBuf::from(var("SEED_CSV", "data/idx_stocks.csv")),
            foreign_source: var("FOREIGN_SOURCE", "zapi"),
            zapi_key: Secret::new(&var("ZAPI_KEY", "")),
            sectors_key: Secret::new(&var("SECTORS_KEY", "")),
        })
    }

    /// Konfigurasi untuk test: tanpa file statis dan tanpa seed.
    pub fn for_tests(database_url: &str) -> Self {
        Self {
            database_url: database_url.to_string(),
            bind_addr: "127.0.0.1:0".into(),
            ingest_at: (17, 0),
            ingest_concurrency: 2,
            backfill_years: 1,
            cache_bars: 300,
            live_enabled: false,
            auth_enabled: false,
            cookie_secure: false,
            live_gap_secs: 3,
            live_interval_min: 5,
            static_dir: None,
            seed_csv: PathBuf::new(),
            foreign_source: "file".into(),
            zapi_key: None,
            sectors_key: None,
        }
    }
}

pub fn parse_hhmm(s: &str) -> Result<(u32, u32)> {
    let Some((h, m)) = s.trim().split_once(':') else { bail!("INGEST_AT harus berformat HH:MM, dapat {s:?}") };
    let (h, m): (u32, u32) = (
        h.parse().with_context(|| format!("jam tidak valid: {s:?}"))?,
        m.parse().with_context(|| format!("menit tidak valid: {s:?}"))?,
    );
    if h > 23 || m > 59 {
        bail!("INGEST_AT di luar rentang: {s:?}");
    }
    Ok((h, m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_never_printed() {
        let mut c = Config::for_tests("");
        c.zapi_key = Secret::new(" rahasia ");
        assert_eq!(c.zapi_key.as_ref().map(Secret::expose), Some("rahasia"));
        assert!(!format!("{c:?}").contains("rahasia"));
        assert!(Secret::new("  ").is_none());
    }

    #[test]
    fn parses_hhmm() {
        assert_eq!(parse_hhmm("17:00").unwrap(), (17, 0));
        assert_eq!(parse_hhmm(" 08:30 ").unwrap(), (8, 30));
        assert!(parse_hhmm("25:00").is_err());
        assert!(parse_hhmm("17:60").is_err());
        assert!(parse_hhmm("abc").is_err());
    }
}
