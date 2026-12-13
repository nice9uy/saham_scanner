//! Pemeriksaan peringatan setelah update data harian: saham baru di scan yang diikuti, dan posisi
//! portofolio yang memburuk. Update intraday tidak memeriksa karena candle hari itu belum final.

use std::collections::HashSet;

use anyhow::Context;
use chrono::NaiveDate;
use shared::{AlertKind, PositionDto, PositionStatus, SignalLevel};

use crate::AppState;
use crate::db::alerts::{self as db, NewAlert};

/// Saham di `now` yang tidak ada di pemeriksaan sebelumnya, urut abjad. Kosong kalau belum ada
/// pembanding, supaya hasil pertama tidak dianggap baru semua.
pub fn new_tickers(prev: Option<&[String]>, now: &[String]) -> Vec<String> {
    let Some(prev) = prev else { return vec![] };
    let prev: HashSet<&String> = prev.iter().collect();
    let mut new: Vec<String> = now.iter().filter(|t| !prev.contains(t)).cloned().collect();
    new.sort();
    new.dedup();
    new
}

fn status_str(s: PositionStatus) -> &'static str {
    match s {
        PositionStatus::Exit => "exit",
        PositionStatus::Warn => "warn",
        PositionStatus::Hold => "hold",
    }
}

fn parse_status(s: &str) -> PositionStatus {
    match s {
        "exit" => PositionStatus::Exit,
        "warn" => PositionStatus::Warn,
        _ => PositionStatus::Hold,
    }
}

/// Angka rupiah dengan titik ribuan, mis. 2.810.
fn rupiah(v: f64) -> String {
    let digits = format!("{:.0}", v.abs());
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    if v < 0.0 { format!("-{out}") } else { out }
}

/// Peringatan kalau posisi lebih mendesak dari pemeriksaan sebelumnya (posisi baru dianggap Hold).
pub fn position_alert(prev: Option<PositionStatus>, p: &PositionDto) -> Option<(AlertKind, String)> {
    if p.status >= prev.unwrap_or(PositionStatus::Hold) {
        return None;
    }
    match p.status {
        PositionStatus::Exit => {
            let stop = p.stop.map(rupiah).unwrap_or_default();
            Some((
                AlertKind::Exit,
                format!("Penutupan {} di bawah trailing stop {stop}. Pertimbangkan untuk menjual.", rupiah(p.close)),
            ))
        }
        PositionStatus::Warn => Some((
            AlertKind::Warn,
            match (p.signal, &p.stop_hit) {
                (Some(SignalLevel::BestSell), _) => "Rating berubah menjadi Best Sell.".to_string(),
                (Some(SignalLevel::Sell), _) => "Rating berubah menjadi Sell.".to_string(),
                (_, Some(day)) => format!("Penutupan pernah di bawah trailing stop pada {day}."),
                _ => "Posisi perlu diperiksa.".to_string(),
            },
        )),
        PositionStatus::Hold => None,
    }
}

/// Dipanggil setelah update harian selesai dan cache dimuat ulang.
pub async fn check(state: &AppState) -> anyhow::Result<()> {
    let Some(date) = sqlx::query_scalar::<_, Option<NaiveDate>>("SELECT max(date) FROM daily_prices").fetch_one(&state.pool).await?
    else {
        return Ok(());
    };
    check_scans(state, date).await?;
    check_positions(state, date).await?;
    db::prune(&state.pool).await?;
    Ok(())
}

async fn check_scans(state: &AppState, date: NaiveDate) -> anyhow::Result<()> {
    let Some(data) = state.cache.snapshot() else { return Ok(()) };
    for scan in db::scans(&state.pool).await? {
        // Seluruh hasil, bukan hanya batas baris yang dipilih saat menyimpan scan.
        let mut req = scan.rules.0.clone();
        req.limit = scanner_core::validate::MAX_LIMIT;
        let allowed = match crate::api::scan::watchlist_tickers(state, &req).await {
            Ok(a) => a,
            Err(e) => {
                tracing::warn!(scan = %scan.name, "scan tidak bisa diperiksa: {e:?}");
                continue;
            }
        };
        let data = data.clone();
        let result = tokio::task::spawn_blocking(move || {
            scanner_core::run_scan_annotated(&data.prices, &data.meta, &req, allowed.as_ref(), Some(&data.annotations))
        })
        .await?;
        let now: Vec<String> = match result {
            Ok(r) => r.rows.into_iter().map(|r| r.ticker).collect(),
            Err(e) => {
                tracing::warn!(scan = %scan.name, "scan tidak bisa diperiksa: {e}");
                continue;
            }
        };
        let new = new_tickers(scan.matches.as_deref(), &now);
        if !new.is_empty() {
            let message = format!("{} saham baru masuk hasil scan.", new.len());
            for user in &scan.followers {
                let alert = NewAlert { user: *user, date, kind: AlertKind::Scan, title: &scan.name, message: &message, tickers: &new };
                db::insert(&state.pool, &alert).await?;
            }
        }
        db::set_matches(&state.pool, scan.id, &now).await?;
    }
    Ok(())
}

async fn check_positions(state: &AppState, date: NaiveDate) -> anyhow::Result<()> {
    for user in db::portfolio_users(&state.pool).await? {
        let portfolio = crate::api::portfolio::load(state, user).await.map_err(|e| anyhow::anyhow!("{e:?}")).context("portofolio")?;
        let before = db::position_states(&state.pool, user).await?;
        for p in &portfolio.positions {
            if let Some((kind, message)) = position_alert(before.get(&p.ticker).map(|s| parse_status(s)), p) {
                let tickers = [p.ticker.clone()];
                let alert = NewAlert { user, date, kind, title: &p.ticker, message: &message, tickers: &tickers };
                db::insert(&state.pool, &alert).await?;
            }
        }
        let states: Vec<(String, &str)> = portfolio.positions.iter().map(|p| (p.ticker.clone(), status_str(p.status))).collect();
        db::replace_position_states(&state.pool, user, &states).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|t| t.to_string()).collect()
    }

    #[test]
    fn new_tickers_need_a_previous_result() {
        assert!(new_tickers(None, &s(&["AAAA"])).is_empty());
        assert_eq!(new_tickers(Some(&s(&["BBBB"])), &s(&["CCCC", "BBBB", "AAAA"])), s(&["AAAA", "CCCC"]));
        assert!(new_tickers(Some(&s(&["AAAA", "BBBB"])), &s(&["AAAA"])).is_empty(), "saham yang keluar tidak diperingatkan");
    }

    fn position(status: PositionStatus, signal: Option<SignalLevel>, stop_hit: Option<&str>) -> PositionDto {
        PositionDto {
            ticker: "AAAA".into(),
            name: String::new(),
            status,
            shares: 100.0,
            avg_price: 3000.0,
            opened: "2026-01-02".into(),
            close: 2810.0,
            change_pct: None,
            value: 281_000.0,
            pnl: 0.0,
            pnl_pct: 0.0,
            ihsg_pct: None,
            stop: Some(2850.0),
            stop_hit: stop_hit.map(Into::into),
            signal,
            split_adjusted: false,
        }
    }

    #[test]
    fn positions_alert_only_when_getting_worse() {
        use PositionStatus::*;
        let exit = position(Exit, None, Some("2026-12-11"));
        let (kind, message) = position_alert(None, &exit).unwrap();
        assert_eq!(kind, AlertKind::Exit);
        assert_eq!(message, "Penutupan 2.810 di bawah trailing stop 2.850. Pertimbangkan untuk menjual.");
        assert_eq!(position_alert(Some(Warn), &exit).map(|a| a.0), Some(AlertKind::Exit));
        assert!(position_alert(Some(Exit), &exit).is_none(), "sudah diperingatkan");

        let sell = position(Warn, Some(SignalLevel::Sell), None);
        assert_eq!(position_alert(Some(Hold), &sell).unwrap().1, "Rating berubah menjadi Sell.");
        assert!(position_alert(Some(Exit), &sell).is_none(), "membaik dari Exit");
        assert!(position_alert(None, &position(Hold, None, None)).is_none());
    }

    #[test]
    fn rupiah_uses_thousand_dots() {
        assert_eq!((rupiah(2810.0), rupiah(1_234_567.4), rupiah(50.0), rupiah(-1500.0)), ("2.810".into(), "1.234.567".into(), "50".into(), "-1.500".into()));
    }
}
