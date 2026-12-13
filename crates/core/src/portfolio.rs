//! Portofolio: harga rata-rata, untung/rugi, trailing stop sejak tanggal beli, dan pembanding IHSG.

use std::collections::{BTreeMap, HashMap};

use polars::prelude::*;
use shared::{
    BUY_FEE_PCT, Indicator, LOT, PortfolioDto, PositionDto, PositionStatus, SELL_FEE_PCT, SignalLevel, TradeDto, TradePlanDto,
    TradeSide,
};

use crate::frame::{Columns, columns, sorted};
use crate::indicators::add_indicators;
use crate::risk::{TRAIL_ATR_MULT, TRAIL_DAYS};
use crate::{CoreError, format_day};

/// Transaksi beserta penyesuaian harganya.
#[derive(Debug, Clone, PartialEq)]
pub struct Trade {
    pub id: i64,
    pub ticker: String,
    pub side: TradeSide,
    /// Hari sejak 1970-01-01.
    pub date: i32,
    pub lots: i32,
    /// Harga yang dibayar, sebelum disesuaikan.
    pub price: f64,
    /// Rasio split sejak transaksi dicatat (2 = 1 saham menjadi 2); lihat [`split_ratio`].
    pub split: f64,
    /// `adj_close / close` pada tanggal transaksi: penyesuaian dividen sesudahnya.
    pub dividend_factor: f64,
}

impl Trade {
    /// Jumlah saham dalam satuan sekarang.
    fn shares(&self) -> f64 {
        f64::from(self.lots) * LOT * self.split
    }

    /// Harga per saham dalam satuan sekarang.
    fn unit_price(&self) -> f64 {
        self.price / self.split
    }
}

/// Rasio split sejak transaksi dicatat, dari penutupan tanggal acuan yang disimpan waktu itu
/// (`recorded`) dan nilainya sekarang (`now`): sumber data menyesuaikan harga lama setelah split.
/// Dibulatkan ke pecahan sederhana; selisih di bawah 5% dianggap koreksi data, bukan split.
pub fn split_ratio(recorded: f64, now: f64) -> f64 {
    let r = recorded / now;
    if !(r.is_finite() && r > 0.0) || (r - 1.0).abs() < 0.05 {
        return 1.0;
    }
    let (up, flip) = if r < 1.0 { (1.0 / r, true) } else { (r, false) };
    let simple = (1..=10).map(f64::from).map(|q| ((up * q).round(), q)).find(|(p, q)| (p / q / up - 1.0).abs() < 0.005);
    match simple {
        Some((p, q)) if flip => q / p,
        Some((p, q)) => p / q,
        None => r,
    }
}

const fn fee(pct: f64) -> f64 {
    pct / 100.0
}

/// Penutupan terakhir pada atau sebelum `day`.
fn close_at(closes: &[(i32, f64)], day: i32) -> Option<f64> {
    closes[..closes.partition_point(|(d, _)| *d <= day)].last().map(|(_, c)| *c)
}

/// Keadaan satu saham setelah semua transaksinya diproses.
#[derive(Default)]
struct Holding {
    shares: f64,
    /// Modal tanpa biaya.
    cost: f64,
    /// Unit IHSG yang bisa dibeli dengan uang yang sama. `None` kalau datanya tidak lengkap.
    ihsg_units: Option<f64>,
    /// Tanggal dan harga (disesuaikan dividen) pembelian yang membuka posisi ini.
    opened: (i32, f64),
    split: bool,
}

#[derive(Default)]
struct Ledger<'a> {
    holdings: BTreeMap<&'a str, Holding>,
    /// Untung/rugi per penjualan: id → (rupiah, persen).
    sales: HashMap<i64, (f64, f64)>,
    /// Hasil IHSG dari bagian yang sudah dijual.
    ihsg_realized: Option<f64>,
}

/// Memproses transaksi menurut tanggal. Pada hari yang sama, pembelian lebih dulu.
fn ledger<'a>(trades: &'a [Trade], ihsg: &[(i32, f64)]) -> Result<Ledger<'a>, CoreError> {
    let mut order: Vec<&Trade> = trades.iter().collect();
    order.sort_by_key(|t| (t.date, t.side == TradeSide::Sell, t.id));
    let mut l = Ledger { ihsg_realized: Some(0.0), ..Default::default() };
    for t in order {
        let h = l.holdings.entry(&t.ticker).or_default();
        let (shares, price) = (t.shares(), t.unit_price());
        let index = close_at(ihsg, t.date);
        match t.side {
            TradeSide::Buy => {
                if h.shares == 0.0 {
                    *h = Holding { ihsg_units: Some(0.0), opened: (t.date, price * t.dividend_factor), ..Default::default() };
                }
                h.shares += shares;
                h.cost += shares * price;
                h.split |= t.split != 1.0;
                h.ihsg_units = h.ihsg_units.zip(index).map(|(u, i)| u + shares * price / i);
            }
            TradeSide::Sell => {
                if shares > h.shares + 1e-6 {
                    return Err(CoreError::Invalid(format!(
                        "{}: penjualan {} lot pada {} melebihi yang dimiliki saat itu ({} lot)",
                        t.ticker,
                        t.lots,
                        format_day(t.date),
                        h.shares / LOT / t.split
                    )));
                }
                let part = shares / h.shares;
                let paid = h.cost * part * (1.0 + fee(BUY_FEE_PCT));
                let pnl = shares * price * (1.0 - fee(SELL_FEE_PCT)) - paid;
                l.sales.insert(t.id, (pnl, pnl / paid * 100.0));
                let index_pnl = h.ihsg_units.zip(index).map(|(u, i)| u * part * i - h.cost * part);
                l.ihsg_realized = l.ihsg_realized.zip(index_pnl).map(|(a, b)| a + b);
                h.ihsg_units = h.ihsg_units.map(|u| u * (1.0 - part));
                h.cost *= 1.0 - part;
                h.shares -= shares;
                if h.shares < 1e-6 {
                    *h = Holding::default();
                }
            }
        }
    }
    Ok(l)
}

/// Menolak transaksi yang menjual lebih banyak daripada yang dimiliki pada tanggal itu.
pub fn check_holdings(trades: &[Trade]) -> Result<(), CoreError> {
    ledger(trades, &[]).map(|_| ())
}

/// Trailing stop sejak pembelian: (batas sekarang, hari pertama penutupan di bawahnya).
///
/// Aturannya sama dengan cara keluar di Uji Sinyal: high tertinggi sejak beli − 3 × ATR 22. High pada
/// hari beli tidak dihitung karena bisa terjadi sebelum sahamnya dibeli.
fn trailing(cols: &Columns, atr: &[f64], group: std::ops::Range<usize>, (day, entry): (i32, f64)) -> (Option<f64>, Option<i32>) {
    let start = group.clone().find(|i| cols.dates[*i] >= day).unwrap_or(group.end - 1);
    let (mut peak, mut stop, mut hit) = (entry, None, None);
    for (i, atr) in atr.iter().enumerate().take(group.end).skip(start) {
        if cols.dates[i] > day {
            peak = peak.max(cols.high[i]);
        }
        let s = peak - TRAIL_ATR_MULT * atr;
        stop = (s.is_finite() && s > 0.0).then_some(s);
        // Bar sebelum tanggal beli (data hari ini belum masuk) hanya dipakai untuk menghitung batas.
        if hit.is_none() && cols.dates[i] >= day && stop.is_some_and(|s| cols.close[i] < s) {
            hit = Some(cols.dates[i]);
        }
    }
    (stop, hit)
}

fn with_atr(prices: &DataFrame) -> Result<(Columns, Vec<f64>), CoreError> {
    let ind = Indicator::Atr { period: TRAIL_DAYS };
    let df = add_indicators(sorted(prices)?, std::slice::from_ref(&ind))?;
    let atr = df.column(&ind.key())?.f64()?.iter().map(|v| v.unwrap_or(f64::NAN)).collect();
    Ok((columns(&df)?, atr))
}

/// `prices`: riwayat lengkap semua saham di `trades`, disesuaikan split dan dividen.
/// `ihsg`: penutupan IHSG, urut tanggal.
pub fn portfolio(
    trades: &[Trade],
    prices: &DataFrame,
    ihsg: &[(i32, f64)],
    names: &HashMap<String, String>,
    signals: &HashMap<String, SignalLevel>,
) -> Result<PortfolioDto, CoreError> {
    if trades.is_empty() {
        return Ok(PortfolioDto::default());
    }
    let l = ledger(trades, ihsg)?;
    let (cols, atr) = with_atr(prices)?;
    let index_now = ihsg.last().map(|(_, c)| *c);

    let mut out = PortfolioDto { ihsg_pnl: l.ihsg_realized, ..Default::default() };
    for (ticker, h) in l.holdings.iter().filter(|(_, h)| h.shares > 0.0) {
        let g = cols
            .groups
            .iter()
            .find(|g| cols.tickers[g.start] == **ticker)
            .ok_or_else(|| CoreError::Invalid(format!("Data harga {ticker} tidak ada")))?;
        let last = g.end - 1;
        let close = cols.close[last];
        let prev = (g.len() > 1).then(|| cols.close[last - 1]).filter(|p| *p > 0.0);
        let (stop, hit) = trailing(&cols, &atr, g.clone(), h.opened);
        let signal = signals.get(*ticker).copied();
        let status = if stop.is_some_and(|s| close < s) {
            PositionStatus::Exit
        } else if hit.is_some() || matches!(signal, Some(SignalLevel::Sell | SignalLevel::BestSell)) {
            PositionStatus::Warn
        } else {
            PositionStatus::Hold
        };
        let (paid, value) = (h.cost * (1.0 + fee(BUY_FEE_PCT)), h.shares * close);
        let pnl = value * (1.0 - fee(SELL_FEE_PCT)) - paid;
        let index_value = h.ihsg_units.zip(index_now).map(|(u, i)| u * i);
        out.ihsg_pnl = out.ihsg_pnl.zip(index_value).map(|(a, v)| a + v - h.cost);
        out.invested += paid;
        out.value += value;
        out.open_pnl += pnl;
        out.positions.push(PositionDto {
            ticker: ticker.to_string(),
            name: names.get(*ticker).cloned().unwrap_or_default(),
            status,
            shares: h.shares,
            avg_price: h.cost / h.shares,
            opened: format_day(h.opened.0),
            close,
            change_pct: prev.map(|p| (close / p - 1.0) * 100.0),
            value,
            pnl,
            pnl_pct: pnl / paid * 100.0,
            ihsg_pct: index_value.map(|v| (v / h.cost - 1.0) * 100.0),
            stop,
            stop_hit: hit.map(format_day),
            signal,
            split_adjusted: h.split,
        });
    }
    out.positions.sort_by(|a, b| a.status.cmp(&b.status).then(b.value.total_cmp(&a.value)));
    out.realized = l.sales.values().map(|(pnl, _)| pnl).sum();

    let mut newest: Vec<&Trade> = trades.iter().collect();
    newest.sort_by_key(|t| std::cmp::Reverse((t.date, t.id)));
    out.trades = newest
        .into_iter()
        .map(|t| {
            let sale = l.sales.get(&t.id);
            TradeDto {
                id: t.id,
                ticker: t.ticker.clone(),
                side: t.side,
                date: format_day(t.date),
                lots: t.lots,
                price: t.price,
                pnl: sale.map(|s| s.0),
                pnl_pct: sale.map(|s| s.1),
            }
        })
        .collect();
    Ok(out)
}

/// Harga terakhir dan jarak trailing stop satu saham, untuk menghitung jumlah lot sebelum membeli.
pub fn trade_plan(prices: &DataFrame, name: &str) -> Result<Option<TradePlanDto>, CoreError> {
    if prices.height() == 0 {
        return Ok(None);
    }
    let (cols, atr) = with_atr(prices)?;
    let (n, last) = (cols.close.len(), cols.close.len() - 1);
    Ok(Some(TradePlanDto {
        ticker: cols.tickers[last].clone(),
        name: name.into(),
        price: cols.close[last],
        stop_distance: Some(atr[last] * TRAIL_ATR_MULT).filter(|d| d.is_finite() && *d > 0.0),
        avg_value: (n >= 20).then(|| (n - 20..n).map(|i| cols.close[i] * cols.volume[i]).sum::<f64>() / 20.0),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backtest::trail_exit;
    use crate::testutil::*;

    fn trade(id: i64, side: TradeSide, day: i32, lots: i32, price: f64) -> Trade {
        Trade { id, ticker: "AAAA".into(), side, date: BASE_DAY + day, lots, price, split: 1.0, dividend_factor: 1.0 }
    }

    fn run_with(trades: &[Trade], df: &DataFrame, ihsg: &[(i32, f64)]) -> PortfolioDto {
        portfolio(trades, df, ihsg, &HashMap::from([("AAAA".to_string(), "Alpha Tbk".to_string())]), &HashMap::new()).unwrap()
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6 * b.abs().max(1.0), "{a} != {b}");
    }

    use TradeSide::{Buy, Sell};

    #[test]
    fn average_price_and_profit_after_fees() {
        let mut c = vec![1000.0; 40];
        c.push(1320.0);
        let d = run_with(&[trade(1, Buy, 10, 10, 1000.0), trade(2, Buy, 20, 10, 1200.0)], &closes(&[("AAAA", c)]), &[]);
        let p = &d.positions[0];
        assert_eq!((p.name.as_str(), p.shares, p.avg_price, p.close), ("Alpha Tbk", 2000.0, 1100.0, 1320.0));
        near(p.change_pct.unwrap(), 32.0);
        let (cost, net) = (2000.0 * 1100.0 * 1.0015, 2000.0 * 1320.0 * 0.9975);
        near(p.pnl, net - cost);
        near(p.pnl_pct, (net / cost - 1.0) * 100.0);
        near(d.invested, cost);
        near(d.value, 2000.0 * 1320.0);
        near(d.open_pnl, net - cost);
        assert_eq!((d.realized, d.ihsg_pnl, p.ihsg_pct), (0.0, None, None), "tanpa data IHSG");
        assert_eq!(p.opened, format_day(BASE_DAY + 10));
        assert_eq!(d.trades.iter().map(|t| t.id).collect::<Vec<_>>(), [2, 1], "terbaru lebih dulu");
    }

    #[test]
    fn selling_realizes_profit_and_keeps_the_average() {
        let df = closes(&[("AAAA", vec![1000.0; 40])]);
        // Dicatat tidak berurutan; perhitungannya tetap menurut tanggal.
        let d = run_with(&[trade(2, Sell, 20, 4, 1500.0), trade(1, Buy, 10, 10, 1000.0)], &df, &[]);
        let sold = 400.0 * (1500.0 * 0.9975 - 1000.0 * 1.0015);
        near(d.realized, sold);
        near(d.trades[0].pnl.unwrap(), sold);
        near(d.trades[0].pnl_pct.unwrap(), (1500.0 * 0.9975 / (1000.0 * 1.0015) - 1.0) * 100.0);
        assert_eq!(d.trades[1].pnl, None);
        assert_eq!((d.positions[0].shares, d.positions[0].avg_price), (600.0, 1000.0));

        let d = run_with(&[trade(1, Buy, 10, 10, 1000.0), trade(2, Sell, 10, 10, 1100.0)], &df, &[]);
        assert!(d.positions.is_empty(), "beli dan jual di hari yang sama");
        assert_eq!((d.invested, d.value, d.open_pnl), (0.0, 0.0, 0.0));
    }

    #[test]
    fn cannot_sell_more_than_owned_at_that_time() {
        let buy = trade(1, Buy, 10, 10, 1000.0);
        assert!(check_holdings(&[buy.clone(), trade(2, Sell, 20, 10, 1000.0)]).is_ok());
        let err = check_holdings(&[buy.clone(), trade(2, Sell, 20, 11, 1000.0)]).unwrap_err();
        assert!(matches!(&err, CoreError::Invalid(m) if m.contains("AAAA") && m.contains("10 lot")), "{err}");
        assert!(check_holdings(&[buy, trade(2, Sell, 9, 1, 1000.0)]).is_err(), "dijual sebelum dibeli");
    }

    #[test]
    fn split_changes_shares_but_not_the_money() {
        // Beli 10 lot di 1000, lalu split 1:2; harga lama ikut disesuaikan menjadi 500.
        let bought = Trade { split: 2.0, ..trade(1, Buy, 10, 10, 1000.0) };
        let d = run_with(&[bought.clone(), trade(2, Sell, 30, 5, 500.0)], &closes(&[("AAAA", vec![500.0; 40])]), &[]);
        let p = &d.positions[0];
        assert_eq!((p.shares, p.avg_price, p.split_adjusted), (1500.0, 500.0, true));
        near(p.pnl_pct, (0.9975 / 1.0015 - 1.0) * 100.0);
        assert!(check_holdings(&[bought, trade(2, Sell, 30, 20, 500.0)]).is_ok(), "20 lot setelah split");
    }

    #[test]
    fn split_ratio_ignores_small_corrections() {
        assert_eq!(split_ratio(1000.0, 500.0), 2.0);
        assert_eq!(split_ratio(1000.0, 1010.0), 1.0);
        assert_eq!(split_ratio(50.0, 500.0), 0.1, "reverse split");
        near(split_ratio(1100.0, 1000.0), 1.1);
        assert_eq!(split_ratio(1000.0, 909.0), 1.1, "harga hasil penyesuaian dibulatkan");
        assert_eq!(split_ratio(0.0, 500.0), 1.0);
        assert_eq!(split_ratio(500.0, f64::NAN), 1.0);
    }

    /// Naik dari 1000 ke ±1590, lalu jatuh; rentang harian 2%.
    fn rise_and_fall() -> Vec<Bar> {
        let c = |i: i32| if i < 60 { 1000.0 + 10.0 * f64::from(i) } else { 1590.0 - 30.0 * f64::from(i - 59) };
        (0..80).map(|i| [c(i), c(i) * 1.01, c(i) * 0.99, c(i), 1e6]).collect()
    }

    #[test]
    fn trailing_stop_matches_the_backtested_exit() {
        let bars_ = rise_and_fall();
        let df = bars(&[("AAAA", bars_.clone())]);
        let d = run_with(&[trade(1, Buy, 31, 1, bars_[31][0])], &df, &[]);
        let p = &d.positions[0];

        let ind = Indicator::Atr { period: TRAIL_DAYS };
        let atr: Vec<f64> =
            values(&add_indicators(df, std::slice::from_ref(&ind)).unwrap(), &ind.key()).iter().map(|v| v.unwrap_or(f64::NAN)).collect();
        let col = |k: usize| bars_.iter().map(|b| b[k]).collect::<Vec<f64>>();
        // Uji Sinyal masuk di open hari setelah sinyal (hari ke-30) dan ikut menghitung high hari itu.
        let (_, days) = trail_exit(&col(1), &col(3), &atr, 30, 80, bars_[31][0]);
        assert_eq!(p.stop_hit, Some(format_day(BASE_DAY + 30 + days as i32)));
        assert_eq!(p.status, PositionStatus::Exit);
        near(p.stop.unwrap(), 1590.0 * 1.01 - 3.0 * atr[79]);
    }

    #[test]
    fn trailing_stop_ignores_highs_before_the_purchase() {
        // Dibeli setelah jatuh: puncak 1590 tidak ikut dihitung.
        let d = run_with(&[trade(1, Buy, 78, 1, 1020.0)], &bars(&[("AAAA", rise_and_fall())]), &[]);
        let p = &d.positions[0];
        assert!(p.stop.unwrap() < 1020.0);
        assert_eq!((p.status, p.stop_hit.clone()), (PositionStatus::Hold, None));
        // Dijual habis lalu dibeli lagi: trailing stop mulai dari pembelian terakhir.
        let again = [trade(1, Buy, 31, 1, 1310.0), trade(2, Sell, 77, 1, 1050.0), trade(3, Buy, 78, 1, 1020.0)];
        let d = run_with(&again, &bars(&[("AAAA", rise_and_fall())]), &[]);
        assert_eq!((d.positions[0].status, d.positions[0].opened.clone()), (PositionStatus::Hold, format_day(BASE_DAY + 78)));
    }

    #[test]
    fn recent_purchase_and_short_history_are_handled() {
        // Dibeli setelah bar terakhir (data hari ini belum masuk).
        let d = run_with(&[trade(1, Buy, 85, 1, 1000.0)], &bars(&[("AAAA", rise_and_fall())]), &[]);
        assert!(d.positions[0].stop.is_some());
        // Saham baru: ATR 22 belum tersedia.
        let d = run_with(&[trade(1, Buy, 2, 1, 1000.0)], &closes(&[("AAAA", vec![1000.0; 5])]), &[]);
        assert_eq!((d.positions[0].stop, d.positions[0].status), (None, PositionStatus::Hold));
    }

    #[test]
    fn compares_with_the_same_money_in_ihsg() {
        let df = closes(&[("AAAA", vec![1000.0; 40])]);
        // Tanggal tanpa data memakai penutupan sebelumnya.
        let ihsg = [(BASE_DAY, 5000.0), (BASE_DAY + 9, 5000.0), (BASE_DAY + 20, 6000.0), (BASE_DAY + 39, 7500.0)];
        let d = run_with(&[trade(1, Buy, 10, 10, 1000.0)], &df, &ihsg);
        near(d.ihsg_pnl.unwrap(), 1e6 * 0.5);
        near(d.positions[0].ihsg_pct.unwrap(), 50.0);
        // Separuh dijual saat IHSG +20%, sisanya ikut sampai +50%.
        let d = run_with(&[trade(1, Buy, 10, 10, 1000.0), trade(2, Sell, 20, 5, 1000.0)], &df, &ihsg);
        near(d.ihsg_pnl.unwrap(), 0.5e6 * 0.2 + 0.5e6 * 0.5);
        near(d.positions[0].ihsg_pct.unwrap(), 50.0);
        let d = run_with(&[trade(1, Buy, 10, 10, 1000.0)], &df, &ihsg[2..]);
        assert_eq!(d.ihsg_pnl, None, "IHSG belum ada saat beli");
    }

    #[test]
    fn urgent_positions_come_first() {
        let flat = vec![[1000.0, 1010.0, 990.0, 1000.0, 1e6]; 80];
        let df = bars(&[("AAAA", rise_and_fall()), ("BBBB", flat.clone()), ("CCCC", flat)]);
        let t = |id, ticker: &str, lots| Trade { ticker: ticker.into(), ..trade(id, Buy, 31, lots, 1000.0) };
        let signals = HashMap::from([("CCCC".to_string(), SignalLevel::Sell)]);
        let d = portfolio(&[t(1, "BBBB", 50), t(2, "CCCC", 1), t(3, "AAAA", 1)], &df, &[], &HashMap::new(), &signals).unwrap();
        let order: Vec<_> = d.positions.iter().map(|p| (p.ticker.as_str(), p.status)).collect();
        assert_eq!(order, [("AAAA", PositionStatus::Exit), ("CCCC", PositionStatus::Warn), ("BBBB", PositionStatus::Hold)]);
    }

    #[test]
    fn plan_uses_last_price_and_atr() {
        let df = bars(&[("AAAA", vec![[1000.0, 1010.0, 990.0, 1000.0, 2e6]; 80])]);
        let p = trade_plan(&df, "Alpha Tbk").unwrap().unwrap();
        assert_eq!((p.ticker.as_str(), p.price), ("AAAA", 1000.0));
        near(p.stop_distance.unwrap(), 60.0);
        near(p.avg_value.unwrap(), 2e9);
        assert!(trade_plan(&closes(&[]), "").unwrap().is_none());
    }
}
