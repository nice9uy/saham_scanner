//! Uji historis aturan Scanner buatan pengguna: setiap kali sebuah saham baru memenuhi aturan, hitung
//! perubahan harga kalau dibeli di open hari berikutnya lalu dijual di penutupan hari ke-N.
//!
//! Pembandingnya rata-rata semua saham yang lolos filter pada hari yang sama. Dibanding "semua
//! hari", cara ini memisahkan kemampuan memilih saham dari pasar yang sedang naik.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use chrono::{Datelike, NaiveDate};
use polars::prelude::*;
use shared::{ScanRequest, StrategyDto, StrategyStatsDto, StrategyVerdict, StrategyYearDto};

use crate::backtest::{COST_PCT, HORIZONS, WARMUP, levels, stats, year_of};
use crate::engine::{AVG_VALUE_COL, avg_value_expr, in_listing, matched_expr, requested_indicators};
use crate::frame::{Columns, columns, sorted};
use crate::indicators::add_indicators;
use crate::{CoreError, MarketRegime, StockMeta, format_day, validate};

/// Sinyal minimal di setiap periode supaya hasilnya layak disimpulkan.
const MIN_SIGNALS: usize = 30;
const HIT_COL: &str = "__hit";
const N: usize = HORIZONS.len();

/// (hari sinyal, hasil dalam persen)
type Trade = (i32, f64);

/// Aturan Scanner beserta filternya, dinilai per hari pada riwayat harga.
pub(crate) struct Rules {
    req: ScanRequest,
    market: MarketRegime,
    meta: HashMap<String, StockMeta>,
    allowed: Option<HashSet<String>>,
}

/// Hasil menilai aturan pada satu kelompok saham. Semua vektor sejajar dengan baris `cols`.
pub(crate) struct Evaluated {
    /// Harga terurut per (ticker, date), untuk indikator tambahan.
    pub df: DataFrame,
    pub cols: Columns,
    /// Saham lolos filter harga dan nilai transaksi hari itu.
    pub eligible: Vec<bool>,
    /// Aturan baru terpenuhi hari itu (kemarin belum).
    pub fresh: Vec<bool>,
    /// Rata-rata nilai transaksi 20 hari (NaN kalau belum ada).
    pub avg_value: Vec<f64>,
    /// Rentang baris per saham yang lolos filter daftar saham dan riwayatnya lebih dari `WARMUP` hari.
    pub groups: Vec<Range<usize>>,
}

impl Rules {
    /// `market`: kondisi IHSG untuk aturan Best Buy (kosong = tanpa aturan itu).
    /// `allowed`: isi watchlist dari `universe.watchlist_id`.
    pub fn new(
        req: ScanRequest,
        market: MarketRegime,
        meta: HashMap<String, StockMeta>,
        allowed: Option<HashSet<String>>,
    ) -> Result<Self, CoreError> {
        validate(&req)?;
        if !req.universe.quality.is_empty() || req.universe.min_win_rate.is_some() {
            return Err(CoreError::Invalid(
                "Filter fundamental dan win rate tidak bisa diuji ke belakang: yang tersedia hanya angka terkini, \
                 sehingga hasilnya akan tampak lebih bagus dari kenyataan"
                    .into(),
            ));
        }
        Ok(Self { req, market, meta, allowed })
    }

    /// Seluruh riwayat satu ticker harus ada dalam satu panggilan.
    pub fn evaluate(&self, prices: &DataFrame) -> Result<Evaluated, CoreError> {
        let u = &self.req.universe;
        let df = sorted(prices)?;
        let levels = if u.signals.is_empty() { None } else { Some(levels(&df, &self.market)?) };
        let scored = add_indicators(df.clone(), &requested_indicators(&self.req))?
            .lazy()
            .with_columns([matched_expr(&self.req)?.alias(HIT_COL), avg_value_expr()?])
            .collect()?;
        let cols = columns(&scored)?;
        let matched: Vec<bool> = scored.column(HIT_COL)?.bool()?.iter().map(|v| v == Some(true)).collect();
        let avg_value: Vec<f64> = scored.column(AVG_VALUE_COL)?.f64()?.iter().map(|v| v.unwrap_or(f64::NAN)).collect();

        // Filter yang berubah setiap hari dinilai dengan angka hari itu. NaN tidak pernah lolos.
        let eligible: Vec<bool> = (0..cols.close.len())
            .map(|t| {
                u.min_price.is_none_or(|p| cols.close[t] >= p)
                    && u.max_price.is_none_or(|p| cols.close[t] <= p)
                    && u.min_avg_value_20d.is_none_or(|v| avg_value[t] >= v)
            })
            .collect();
        let hit: Vec<bool> = (0..cols.close.len())
            .map(|t| {
                matched[t]
                    && eligible[t]
                    && levels.as_ref().is_none_or(|l| l[t].is_some_and(|level| u.signals.contains(&level)))
            })
            .collect();
        let mut fresh = vec![false; hit.len()];
        let mut groups = Vec::new();
        for g in &cols.groups {
            for t in g.start + 1..g.end {
                fresh[t] = hit[t] && !hit[t - 1];
            }
            let ticker = &cols.tickers[g.start];
            if g.len() > WARMUP + 1
                && self.allowed.as_ref().is_none_or(|a| a.contains(ticker))
                && in_listing(u, self.meta.get(ticker))
            {
                groups.push(g.clone());
            }
        }
        Ok(Evaluated { df, cols, eligible, fresh, avg_value, groups })
    }
}

/// Mengumpulkan hasil per kelompok saham supaya seluruh riwayat tidak perlu dimuat sekaligus.
pub struct Strategy {
    rules: Rules,
    trades: [Vec<Trade>; N],
    /// Jumlah dan banyaknya hasil semua saham yang lolos filter, per hari.
    days: BTreeMap<i32, [(f64, u32); N]>,
    tickers: usize,
}

impl Strategy {
    /// `market`: kondisi IHSG untuk aturan Best Buy (kosong = tanpa aturan itu).
    /// `allowed`: isi watchlist dari `universe.watchlist_id`.
    pub fn new(
        req: ScanRequest,
        market: MarketRegime,
        meta: HashMap<String, StockMeta>,
        allowed: Option<HashSet<String>>,
    ) -> Result<Self, CoreError> {
        let rules = Rules::new(req, market, meta, allowed)?;
        Ok(Self { rules, trades: Default::default(), days: BTreeMap::new(), tickers: 0 })
    }

    /// Menambahkan satu kelompok saham. Seluruh riwayat satu ticker harus ada dalam satu panggilan.
    pub fn add(&mut self, prices: &DataFrame) -> Result<(), CoreError> {
        if prices.height() == 0 {
            return Ok(());
        }
        let Evaluated { cols, eligible, fresh, groups, .. } = self.rules.evaluate(prices)?;
        for g in &groups {
            let mut used = false;
            for t in g.start + WARMUP..g.end - 1 {
                let Some(entry) = cols.entry_after(t).filter(|_| eligible[t]) else {
                    continue;
                };
                for (k, h) in HORIZONS.iter().enumerate() {
                    let exit = t + *h as usize;
                    if exit >= g.end {
                        break;
                    }
                    if !cols.close[exit].is_finite() {
                        continue;
                    }
                    let r = (cols.close[exit] / entry - 1.0) * 100.0;
                    used = true;
                    let day = &mut self.days.entry(cols.dates[t]).or_default()[k];
                    day.0 += r;
                    day.1 += 1;
                    if fresh[t] {
                        self.trades[k].push((cols.dates[t], r));
                    }
                }
            }
            self.tickers += usize::from(used);
        }
        Ok(())
    }

    pub fn finish(self) -> StrategyDto {
        let days: Vec<i32> = self.days.keys().copied().collect();
        let split = days.get(days.len() * 2 / 3).copied().unwrap_or_default();
        let period = |keep: &dyn Fn(i32) -> bool| -> Vec<StrategyStatsDto> { (0..N).map(|k| self.stats(k, keep)).collect() };

        let (all, early, late) = (period(&|_| true), period(&|d| d < split), period(&|d| d >= split));
        let mut years: Vec<i32> = days.iter().map(|d| year_of(*d)).collect();
        years.dedup();
        let day = |d: Option<&i32>| d.map(|d| format_day(*d)).unwrap_or_default();
        StrategyDto {
            from: day(days.first()),
            to: day(days.last()),
            split: if days.is_empty() { String::new() } else { format_day(split) },
            tickers: self.tickers,
            cost_pct: COST_PCT,
            horizons: HORIZONS.to_vec(),
            verdicts: (0..N).map(|k| verdict(&all[k], &early[k], &late[k])).collect(),
            yearly: years.iter().map(|y| StrategyYearDto { year: *y, stats: period(&|d| year_of(d) == *y) }).collect(),
            all,
            early,
            late,
        }
    }

    fn stats(&self, k: usize, keep: &dyn Fn(i32) -> bool) -> StrategyStatsDto {
        let trades: Vec<Trade> = self.trades[k].iter().copied().filter(|(d, _)| keep(*d)).collect();
        let returns: Vec<f64> = trades.iter().map(|(_, r)| *r).collect();
        if returns.is_empty() {
            return StrategyStatsDto::default();
        }
        // Setiap sinyal sendiri ikut terhitung di harinya, jadi pembaginya tidak pernah nol.
        let same_day = |d: i32| {
            let (sum, n) = self.days[&d][k];
            sum / f64::from(n)
        };
        let excess: Vec<(i32, f64)> = trades.iter().map(|(d, r)| (month_of(*d), r - same_day(*d))).collect();
        let n = trades.len() as f64;
        StrategyStatsDto {
            stats: stats(&returns, false),
            same_day: Some(trades.iter().map(|(d, _)| same_day(*d)).sum::<f64>() / n),
            edge: Some(excess.iter().map(|(_, e)| e).sum::<f64>() / n),
            margin: margin(&excess),
        }
    }
}

/// Nomor urut bulan kalender.
fn month_of(days_since_epoch: i32) -> i32 {
    NaiveDate::from_num_days_from_ce_opt(days_since_epoch + 719_163).map_or(0, |d| d.year() * 12 + d.month0() as i32)
}

/// 2 × galat baku rata-rata `excess` = (bulan, selisih). Sinyal di bulan yang sama bergerak bersama,
/// jadi setiap bulan dihitung sebagai satu kelompok; kalau tidak, batasnya tampak terlalu sempit.
fn margin(excess: &[(i32, f64)]) -> Option<f64> {
    let n = excess.len() as f64;
    let mean = excess.iter().map(|(_, e)| e).sum::<f64>() / n;
    let mut months: BTreeMap<i32, f64> = BTreeMap::new();
    for (m, e) in excess {
        *months.entry(*m).or_default() += e - mean;
    }
    let g = months.len() as f64;
    (months.len() > 1).then(|| 2.0 * months.values().map(|s| s * s).sum::<f64>().sqrt() / n * (g / (g - 1.0)).sqrt())
}

fn verdict(all: &StrategyStatsDto, early: &StrategyStatsDto, late: &StrategyStatsDto) -> StrategyVerdict {
    if early.stats.count.min(late.stats.count) < MIN_SIGNALS {
        return StrategyVerdict::TooFew;
    }
    let (Some(edge), Some(margin), Some(e), Some(l)) = (all.edge, all.margin, early.edge, late.edge) else {
        return StrategyVerdict::TooFew;
    };
    if edge > margin && e > 0.0 && l > 0.0 {
        StrategyVerdict::Works
    } else if edge < -margin && e < 0.0 && l < 0.0 {
        StrategyVerdict::Avoid
    } else if edge > 0.0 {
        StrategyVerdict::Unproven
    } else {
        StrategyVerdict::NoEdge
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;
    use shared::{BacktestStatsDto, Comparator, Condition, Indicator, Operand, QualityLevel, SignalLevel};

    fn above(value: f64) -> ScanRequest {
        ScanRequest::new(vec![Condition::new(
            Operand::indicator(Indicator::Close),
            Comparator::Gt,
            Operand::constant(value),
        )])
    }

    fn run(req: ScanRequest, meta: HashMap<String, StockMeta>, prices: &DataFrame) -> StrategyDto {
        let mut s = Strategy::new(req, MarketRegime::default(), meta, None).unwrap();
        s.add(prices).unwrap();
        s.finish()
    }

    /// 250 hari di 100, lalu melompat ke 200 dan naik 2 per hari.
    fn jump() -> Vec<f64> {
        (0..300).map(|i| if i < 250 { 100.0 } else { 200.0 + 2.0 * f64::from(i - 250) }).collect()
    }

    fn near(a: Option<f64>, b: f64) {
        assert!(a.is_some_and(|a| (a - b).abs() < 1e-6), "{a:?} != {b}");
    }

    #[test]
    fn buys_next_open_once_and_compares_with_same_day() {
        let df = closes(&[("JUMP", jump()), ("FLAT", vec![100.0; 300])]);
        let d = run(above(150.0), HashMap::new(), &df);
        assert_eq!((d.tickers, d.horizons.as_slice()), (2, &[5, 10, 20][..]));
        // Aturan terpenuhi terus sejak hari ke-250, tapi sinyalnya hanya sekali.
        let s = &d.all[0];
        assert_eq!(s.stats.count, 1);
        // Beli di open hari 251 (202), jual di close hari 255 (210).
        near(s.stats.avg, (210.0 / 202.0 - 1.0) * 100.0);
        // Pada hari yang sama FLAT 0%, jadi rata-rata kedua saham separuhnya.
        near(s.same_day, (210.0 / 202.0 - 1.0) * 50.0);
        near(s.edge, (210.0 / 202.0 - 1.0) * 50.0);
        assert_eq!(s.margin, None, "satu bulan saja tidak bisa mengukur kebetulan");
        assert_eq!(d.verdicts[0], StrategyVerdict::TooFew);
    }

    #[test]
    fn batches_give_the_same_result_as_one_frame() {
        let (a, b) = (("JUMP", jump()), ("WAVE", wave(300, 140.0, 20.0, 0.1)));
        let whole = run(above(150.0), HashMap::new(), &closes(&[a.clone(), b.clone()]));
        let mut s = Strategy::new(above(150.0), MarketRegime::default(), HashMap::new(), None).unwrap();
        s.add(&closes(&[a])).unwrap();
        s.add(&closes(&[b])).unwrap();
        let parts = s.finish();
        assert!(whole.all[0].stats.count > 3);
        assert_eq!(parts, whole);
    }

    #[test]
    fn filters_apply_to_signals_and_comparison() {
        let df = closes(&[("JUMP", jump()), ("FLAT", vec![100.0; 300])]);
        let meta = |sector: &str| StockMeta { name: String::new(), sector: Some(sector.into()), board: None };
        let meta = HashMap::from([("JUMP".to_string(), meta("Energi")), ("FLAT".to_string(), meta("Keuangan"))]);
        let mut req = above(150.0);
        req.universe.sectors = vec!["Energi".into()];
        let d = run(req.clone(), meta.clone(), &df);
        assert_eq!((d.tickers, d.all[0].stats.count), (1, 1));
        near(d.all[0].edge, 0.0);
        req.universe.sectors = vec!["Keuangan".into()];
        assert_eq!(run(req, meta, &df).all[0].stats.count, 0);

        // Nilai transaksi dinilai per hari: JUMP baru lolos setelah harganya melompat.
        let mut req = above(50.0);
        req.universe.min_avg_value_20d = Some(150.0 * 1e6);
        assert_eq!(run(req, HashMap::new(), &df).tickers, 1);

        let mut s = Strategy::new(above(150.0), MarketRegime::default(), HashMap::new(), Some(HashSet::from(["FLAT".into()]))).unwrap();
        s.add(&df).unwrap();
        assert_eq!(s.finish().all[0].stats.count, 0, "watchlist");
    }

    #[test]
    fn rating_filter_uses_the_rating_of_that_day() {
        let wavy: Vec<f64> = (0..400).map(|i| 2000.0 + 3.0 * f64::from(i) + 60.0 * (f64::from(i) * 0.16).sin()).collect();
        let df = closes(&[("WAVE", wavy)]);
        let mut req = ScanRequest::new(vec![]);
        req.universe.signals = vec![SignalLevel::BestBuy];
        let d = run(req.clone(), HashMap::new(), &df);
        // Sama dengan jumlah sinyal Best Buy di Uji Sinyal.
        let mut bt = crate::Backtest::new(false, MarketRegime::default());
        bt.add(&df).unwrap();
        let bt = bt.finish();
        let expected = bt.rows.iter().find(|r| r.level == Some(SignalLevel::BestBuy)).unwrap().stats[0].clone();
        assert!(expected.count > 0);
        assert_eq!(d.all[0].stats, expected);

        // IHSG selalu turun: Best Buy dibatalkan.
        let falling: Vec<(i32, f64)> = (0..400).map(|i| (BASE_DAY + i, 9000.0 - f64::from(i))).collect();
        let mut s = Strategy::new(req, MarketRegime::from_closes(&falling), HashMap::new(), None).unwrap();
        s.add(&df).unwrap();
        assert_eq!(s.finish().all[0].stats.count, 0);
    }

    #[test]
    fn later_prices_do_not_change_earlier_signals() {
        let full = wave(420, 140.0, 20.0, 0.1);
        let mut changed = full.clone();
        changed[320..].iter_mut().for_each(|p| *p *= 3.0);
        let early = |series: Vec<f64>| {
            let mut s = Strategy::new(above(150.0), MarketRegime::default(), HashMap::new(), None).unwrap();
            s.add(&closes(&[("WAVE", series)])).unwrap();
            // Sinyal yang seluruh transaksinya selesai sebelum hari ke-320.
            s.trades[0].iter().copied().filter(|(d, _)| *d + 5 < BASE_DAY + 320).collect::<Vec<_>>()
        };
        let a = early(full);
        assert!(!a.is_empty());
        assert_eq!(a, early(changed));
    }

    #[test]
    fn periods_split_all_signals() {
        let d = run(above(150.0), HashMap::new(), &closes(&[("WAVE", wave(900, 140.0, 20.0, 0.02)), ("FLAT", vec![100.0; 900])]));
        for k in 0..3 {
            let n = |s: &[StrategyStatsDto]| s[k].stats.count;
            assert!(n(&d.early) > 0 && n(&d.late) > 0);
            assert_eq!(n(&d.early) + n(&d.late), n(&d.all));
            assert_eq!(d.yearly.iter().map(|y| n(&y.stats)).sum::<usize>(), n(&d.all));
        }
        assert!(d.from < d.split && d.split < d.to);
    }

    #[test]
    fn skips_entries_that_could_not_be_bought() {
        // Aturan terpenuhi di hari ke-250 (harga 200); `next` adalah bar hari berikutnya.
        let result = |next: Bar| {
            let mut jump: Vec<Bar> = jump().into_iter().map(|c| [c, c, c, c, 1e6]).collect();
            jump[251] = next;
            let d = run(above(150.0), HashMap::new(), &bars(&[("JUMP", jump), ("FLAT", vec![[100.0, 100.0, 100.0, 100.0, 1e6]; 300])]));
            (d.all[0].stats.count, d.all[0].same_day.is_some())
        };
        assert_eq!(result([250.0, 250.0, 250.0, 250.0, 1e6]), (0, false), "terkunci di batas atas");
        assert_eq!(result([200.0, 200.0, 200.0, 200.0, 0.0]), (0, false), "tidak ada transaksi");
        assert_eq!(result([250.0, 250.0, 240.0, 245.0, 1e6]), (1, true), "dibuka tinggi tapi masih diperdagangkan");
        assert_eq!(result([204.0, 204.0, 204.0, 204.0, 1e6]), (1, true), "satu harga, naik sedikit");
        assert_eq!(result([160.0, 160.0, 160.0, 160.0, 1e6]), (1, true), "terkunci di batas bawah bisa dibeli");
    }

    #[test]
    fn rejects_filters_without_history() {
        let new = |f: fn(&mut ScanRequest)| {
            let mut req = above(1.0);
            f(&mut req);
            Strategy::new(req, MarketRegime::default(), HashMap::new(), None).err()
        };
        assert!(matches!(new(|r| r.universe.quality = vec![QualityLevel::Healthy]), Some(CoreError::Invalid(_))));
        assert!(matches!(new(|r| r.universe.min_win_rate = Some(60.0)), Some(CoreError::Invalid(_))));
        assert!(matches!(new(|r| r.conditions.clear()), Some(CoreError::Invalid(_))));
        assert!(new(|_| ()).is_none());
    }

    #[test]
    fn empty_history_gives_empty_result() {
        let d = run(above(1.0), HashMap::new(), &closes(&[("SHRT", vec![100.0; 50])]));
        assert_eq!((d.tickers, d.all[0].stats.count, d.from.as_str()), (0, 0, ""));
    }

    #[test]
    fn margin_treats_signals_in_one_month_as_one_group() {
        // Bulan 1: 1 dan 1; bulan 2: 3. Rata-rata 5/3, simpangan per bulan −4/3 dan +4/3.
        // Galat baku = √(32/9) / 3 × √(2/1) = 8/9.
        near(margin(&[(1, 1.0), (1, 1.0), (2, 3.0)]), 16.0 / 9.0);
        assert_eq!(margin(&[(1, 1.0), (1, 2.0)]), None);
        assert_eq!(margin(&[]), None);
    }

    #[test]
    fn verdict_needs_both_periods_and_more_than_luck() {
        let s = |count, edge, margin| StrategyStatsDto {
            stats: BacktestStatsDto { count, ..Default::default() },
            same_day: Some(0.0),
            edge: Some(edge),
            margin: Some(margin),
        };
        let v = |all: (f64, f64), early: (usize, f64), late: (usize, f64)| {
            verdict(&s(early.0 + late.0, all.0, all.1), &s(early.0, early.1, 9.0), &s(late.0, late.1, 9.0))
        };
        assert_eq!(v((1.0, 0.5), (200, 1.2), (100, 0.6)), StrategyVerdict::Works);
        assert_eq!(v((1.0, 1.5), (200, 1.2), (100, 0.6)), StrategyVerdict::Unproven, "masih dalam batas kebetulan");
        assert_eq!(v((1.0, 0.5), (200, 2.0), (100, -0.1)), StrategyVerdict::Unproven, "hilang di periode akhir");
        assert_eq!(v((-0.2, 0.5), (200, -0.2), (100, -0.2)), StrategyVerdict::NoEdge);
        assert_eq!(v((-1.0, 0.5), (200, -1.2), (100, -0.6)), StrategyVerdict::Avoid);
        assert_eq!(v((5.0, 0.5), (200, 5.0), (29, 5.0)), StrategyVerdict::TooFew);
    }
}
