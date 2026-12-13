//! Perintah baris: `backend create-superuser [nama]` (lewat `scripts/create-superuser.sh`) dan
//! `backend foreign ...` (lewat `scripts/dana-asing.sh`).

use std::io::{BufRead, IsTerminal, Write};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use scanner_core::foreign::HEAVY_SHARE;
use shared::{StrategyStatsDto, StrategyVerdict};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

use crate::config::Config;
use crate::error::AppError;
use crate::foreign::trial::Trial;
use crate::{MIGRATOR, auth, db, foreign as flows};

/// Pesan validasi tanpa format internal (`BadRequest("...")`).
fn plain(e: AppError) -> anyhow::Error {
    match e {
        AppError::BadRequest(m) => anyhow::anyhow!(m),
        other => anyhow::anyhow!("{other:?}"),
    }
}

fn prompt(label: &str) -> Result<String> {
    print!("{label}");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// Password dari `SUPERUSER_PASSWORD` (tanpa terminal), atau diketik dua kali tanpa tampil di layar.
fn read_password() -> Result<String> {
    if let Ok(p) = std::env::var("SUPERUSER_PASSWORD").map(|p| p.trim().to_string())
        && !p.is_empty()
    {
        return Ok(p);
    }
    if !std::io::stdin().is_terminal() {
        bail!("Tidak ada terminal untuk mengetik password. Jalankan dengan `podman exec -it`, atau isi SUPERUSER_PASSWORD.");
    }
    let first = rpassword::prompt_password("Password (minimal 8 karakter): ")?;
    let second = rpassword::prompt_password("Ulangi password: ")?;
    if first != second {
        bail!("Password tidak sama");
    }
    Ok(first)
}

async fn connect(config: &Config) -> Result<PgPool> {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&config.database_url)
        .await
        .context("tidak bisa terhubung ke database")?;
    MIGRATOR.run(&pool).await.context("migrasi database gagal")?;
    Ok(pool)
}

pub async fn create_superuser(config: Config, username: Option<String>) -> Result<()> {
    let username = match username {
        Some(u) => u.trim().to_string(),
        None => prompt("Nama pengguna: ")?,
    };
    auth::validate_username(&username).map_err(plain)?;
    let password = read_password()?;
    auth::validate_password(&password).map_err(plain)?;

    let pool = connect(&config).await?;
    let hash = tokio::task::spawn_blocking(move || auth::hash_password(&password)).await?.map_err(plain)?;
    if db::users::upsert_superuser(&pool, &username, &hash).await? {
        println!("Superuser {username} dibuat. Silakan login.");
    } else {
        println!("Password {username} diganti dan semua sesinya dikeluarkan. Silakan login lagi.");
    }
    Ok(())
}

const FOREIGN_USAGE: &str = "Pemakaian: foreign plan [jumlah saham] | foreign fetch [jumlah saham] | foreign import FILE... | foreign test";
/// Jumlah saham default: 110 × 5 Zap = 550, masih di bawah kuota gratis Zapi (600 Zap per bulan).
const FOREIGN_STOCKS: usize = 110;
/// Jeda antar saham; Zapi membatasi 100 permintaan per menit.
const FOREIGN_GAP: Duration = Duration::from_secs(1);

pub async fn foreign(config: Config, args: &[String]) -> Result<()> {
    let count = || args.get(1).map_or(Ok(FOREIGN_STOCKS), |n| n.parse().with_context(|| format!("jumlah saham tidak valid: {n}")));
    match args.first().map(String::as_str) {
        Some(command @ ("plan" | "fetch")) => {
            let source = flows::source(&config)?;
            let pool = connect(&config).await?;
            let plan = flows::plan(&pool, count()?).await?;
            let cost: u32 = plan.iter().map(|(c, from)| source.cost(*from, c.last)).sum();
            println!("{} saham perlu diambil dari {}, biaya {cost} {}.", plan.len(), source.name(), source.unit());
            if command == "plan" {
                println!("{}", plan.iter().map(|(c, _)| c.ticker.as_str()).collect::<Vec<_>>().join(" "));
                return Ok(());
            }
            let report = flows::fetch(&pool, source.as_ref(), count()?, FOREIGN_GAP).await?;
            println!("{} saham tersimpan.", report.fetched);
            if !report.failed.is_empty() {
                println!("Dilewati: {}", report.failed.join(" "));
            }
            match report.stopped {
                Some(reason) => bail!("berhenti sebelum selesai: {reason}. Jalankan lagi untuk melanjutkan; yang sudah tersimpan tidak diambil ulang"),
                None => Ok(()),
            }
        }
        Some("import") if args.len() > 1 => {
            let pool = connect(&config).await?;
            for path in &args[1..] {
                let data = std::fs::read(path).with_context(|| format!("membuka {path}"))?;
                let name = std::path::Path::new(path).file_name().unwrap_or_default().to_string_lossy();
                println!("{name}: {} baris tersimpan", flows::import(&pool, &name, &data).await?);
            }
            Ok(())
        }
        Some("test") => {
            let pool = connect(&config).await?;
            println!("{}", foreign_report(&flows::trial::run(&pool).await.map_err(plain)?));
            Ok(())
        }
        _ => bail!(FOREIGN_USAGE),
    }
}

fn foreign_report(trial: &Trial) -> String {
    let pct = |v: Option<f64>| v.map_or("-".into(), |v| format!("{v:+.2}"));
    let mut out = Vec::new();
    if let Some(d) = trial.results.first().map(|r| &r.result).filter(|d| !d.from.is_empty()) {
        out.push(format!("{} sampai {}, {} saham, periode akhir mulai {}. Selisih = poin persen terhadap saham lain pada hari yang sama.", d.from, d.to, d.tickers, d.split));
    }
    for (r, chance) in trial.results.iter().zip(&trial.chance) {
        let side = if r.rule.buying { "beli" } else { "jual" };
        out.push(format!("\nAsing {side} bersih ≥ {HEAVY_SHARE}% dari transaksi {} hari", r.rule.days));
        out.push(format!("{:>6} {:>7} {:>9} {:>9} {:>8} {:>7} {:>7} {:>9}  kesimpulan", "hari", "sinyal", "rata-rata", "selisih", "± batas", "awal", "akhir", "kebetulan"));
        for (k, h) in r.result.horizons.iter().enumerate() {
            let s: &StrategyStatsDto = &r.result.all[k];
            let verdict = match r.result.verdicts[k] {
                StrategyVerdict::TooFew => "sinyal terlalu sedikit",
                StrategyVerdict::Works => "TERBUKTI lebih baik",
                StrategyVerdict::Unproven => "belum terbukti",
                StrategyVerdict::NoEdge => "tidak lebih baik",
                StrategyVerdict::Avoid => "TERBUKTI lebih lemah",
            };
            out.push(format!("{h:>6} {:>7} {:>9} {:>9} {:>8} {:>7} {:>7} {:>9}  {verdict}", s.stats.count, pct(s.stats.avg),
                pct(s.edge), s.margin.map_or("-".into(), |m| format!("{m:.2}")), pct(r.result.early[k].edge), pct(r.result.late[k].edge),
                chance[k].map_or("-".into(), |c| format!("{:.1}%", c * 100.0))));
        }
    }
    out.join("\n")
}
