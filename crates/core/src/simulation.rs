//! Simulasi Modal: aturan Scanner dijalankan dengan modal dan jumlah posisi terbatas, hari demi hari.
//! Berbeda dengan Uji Strategi yang menghitung rata-rata per sinyal, di sini sinyal bisa terlewat karena
//! uangnya sedang terpakai, dan kerugian beruntun menggerus modal.


use std::collections::{BTreeMap, HashMap, HashSet};

use polars::prelude::*;
use shared::{
    DrawdownDto, Indicator, SimExit, SimPointDto, SimSpreadDto, SimTradeDto, SimYearDto, SimulationDto, SimulationRequest,
};

use crate::backtest::{WARMUP, trail_exit_at, year_of};
use crate::indicators::add_indicators;
use crate::risk::TRAIL_DAYS;
use crate::strategy::Rules;
use crate::{CoreError, MarketRegime, StockMeta, format_day};

/// Perkiraan biaya beli dan jual (termasuk pajak penjualan), sama dengan Uji Sinyal dan Portofolio.
const BUY_COST: f64 = 0.0015;
const SELL_COST: f64 = 0.0025;
const LOT: f64 = 100.0;
/// Banyaknya percobaan dengan urutan sinyal acak.
const SPREAD_RUNS: usize = 200;

/// Satu sinyal yang bisa dibeli keesokan harinya.
struct Candidate {
    ticker: String,
    /// Tanggal beli (hari sejak 1970-01-01) dan harganya (open).
    entry: i32,
    price: f64,
    /// Rata-rata nilai transaksi 20 hari pada hari sinyal: kalau posisi tidak cukup untuk semua sinyal,
    /// saham yang lebih likuid didahulukan.
    rank: f64,
    /// Penutupan dari hari beli sampai hari jual (atau akhir riwayat).
    path: Vec<(i32, f64)>,
    /// `None` = belum dijual saat riwayatnya habis.
    exit: Option<i32>,
}

struct Position {
    candidate: usize,
    shares: f64,
    /// Uang yang keluar saat membeli, termasuk biaya.
    paid: f64,
    last: f64,
    cursor: usize,
}

/// Mengumpulkan sinyal per kelompok saham supaya seluruh riwayat tidak perlu dimuat sekaligus, lalu
/// menjalankan simulasinya di `finish`.
pub struct Simulation {
    rules: Rules,
    capital: f64,
    max_positions: usize,
    exit: SimExit,
    candidates: Vec<Candidate>,
    /// Semua hari bursa sejak indikator saham pertama terisi.
    days: HashSet<i32>,
    start: Option<i32>,
}

impl Simulation {
    pub fn new(
        req: SimulationRequest,
        market: MarketRegime,
        meta: HashMap<String, StockMeta>,
        allowed: Option<HashSet<String>>,
    ) -> Result<Self, CoreError> {
        let invalid = |m: &str| Err(CoreError::Invalid(m.into()));
        if !(SimulationRequest::MIN_CAPITAL..=SimulationRequest::MAX_CAPITAL).contains(&req.capital) {
            return invalid("Modal awal minimal Rp1 juta");
        }
        if !(1..=SimulationRequest::MAX_POSITIONS).contains(&req.max_positions) {
            return invalid("Jumlah posisi harus 1 sampai 20");
        }
        if let SimExit::Hold { days } = req.exit
            && !SimulationRequest::HOLD_DAYS.contains(&days)
        {
            return invalid("Lama pegang harus 5, 10, atau 20 hari");
        }
        Ok(Self {
            rules: Rules::new(req.rules, market, meta, allowed)?,
            capital: req.capital,
            max_positions: req.max_positions as usize,
            exit: req.exit,
            candidates: Vec::new(),
            days: HashSet::new(),
            start: None,
        })
    }

    /// Menambahkan satu kelompok saham. Seluruh riwayat satu ticker harus ada dalam satu panggilan.
    pub fn add(&mut self, prices: &DataFrame) -> Result<(), CoreError> {
        if prices.height() == 0 {
            return Ok(());
        }
        let e = self.rules.evaluate(prices)?;
        let atr = match self.exit {
            SimExit::Trailing => {
                let ind = Indicator::Atr { period: TRAIL_DAYS };
                let df = add_indicators(e.df.clone(), std::slice::from_ref(&ind))?;
                df.column(&ind.key())?.f64()?.iter().map(|v| v.unwrap_or(f64::NAN)).collect()
            }
            SimExit::Hold { .. } => Vec::new(),
        };
        let c = &e.cols;
        for g in &e.groups {
            let first = c.dates[g.start + WARMUP];
            self.start = Some(self.start.map_or(first, |s| s.min(first)));
            self.days.extend(&c.dates[g.start..g.end]);
            for t in g.start + WARMUP..g.end - 1 {
                if !e.fresh[t] {
                    continue;
                }
                let Some(price) = c.entry_after(t) else {
                    continue;
                };
                let exit = match self.exit {
                    SimExit::Hold { days } => Some(t + days as usize).filter(|x| *x < g.end),
                    SimExit::Trailing => trail_exit_at(&c.high, &c.close, &atr, t, g.end, price),
                };
                let path = (t + 1..=exit.unwrap_or(g.end - 1))
                    .filter(|j| c.close[*j].is_finite())
                    .map(|j| (c.dates[j], c.close[j]))
                    .collect();
                self.candidates.push(Candidate {
                    ticker: c.tickers[t].clone(),
                    entry: c.dates[t + 1],
                    price,
                    rank: if e.avg_value[t].is_finite() { e.avg_value[t] } else { 0.0 },
                    path,
                    exit: exit.map(|x| c.dates[x]),
                });
            }
        }
        Ok(())
    }

    pub fn finish(mut self, ihsg: &[(i32, f64)]) -> SimulationDto {
        let Some(start) = self.start else {
            return empty(self.capital);
        };
        let mut days: Vec<i32> = self.days.iter().copied().filter(|d| *d >= start).collect();
        days.sort_unstable();
        // Urutan beli pada hari yang sama: yang lebih likuid dulu, lalu menurut kode.
        self.candidates.sort_by(|a, b| a.entry.cmp(&b.entry).then(b.rank.total_cmp(&a.rank)).then(a.ticker.cmp(&b.ticker)));
        let mut by_day: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
        for (i, c) in self.candidates.iter().enumerate().filter(|(_, c)| c.entry >= start) {
            by_day.entry(c.entry).or_default().push(i);
        }

        let Played { curve, mut trades, signals, skipped_full, skipped_cash, costs, exposure } = self.play(&days, &by_day, None);
        trades.sort_by(|a, b| b.entry_date.cmp(&a.entry_date).then(a.ticker.cmp(&b.ticker)));
        let equity = curve.last().map_or(self.capital, |p| p.1);

        let ihsg_curve = index_curve(ihsg, &days, self.capital);
        let (first, last) = (days[0], *days.last().expect("hari simulasi tidak kosong"));
        let years = f64::from(last - first) / 365.25;
        let growth = equity / self.capital;
        SimulationDto {
            from: format_day(first),
            to: format_day(last),
            capital: self.capital,
            final_equity: equity,
            total_return: (growth - 1.0) * 100.0,
            cagr: if years > 0.0 { (growth.powf(1.0 / years) - 1.0) * 100.0 } else { 0.0 },
            drawdown: drawdown(&curve),
            ihsg_return: ihsg_curve.as_ref().map(|c| (c.last().map_or(1.0, |p| p.1) / self.capital - 1.0) * 100.0),
            ihsg_drawdown: ihsg_curve.as_deref().map(drawdown),
            signals,
            skipped_full,
            skipped_cash,
            exposure: exposure / days.len() as f64 * 100.0,
            costs,
            spread: (skipped_full + skipped_cash > 0).then(|| self.spread(&days, &by_day, ihsg_curve.as_deref())),
            yearly: yearly(&curve, ihsg_curve.as_deref(), self.capital),
            curve: curve
                .iter()
                .enumerate()
                .map(|(i, (d, e))| SimPointDto {
                    date: format_day(*d),
                    equity: *e,
                    ihsg: ihsg_curve.as_ref().map(|c| c[i].1),
                })
                .collect(),
            trades,
        }
    }
}

impl Simulation {
    /// Menjalankan simulasi hari demi hari. `shuffle`: sinyal pada hari yang sama diambil dalam urutan acak,
    /// bukan yang paling likuid lebih dulu.
    fn play(&self, days: &[i32], by_day: &BTreeMap<i32, Vec<usize>>, mut shuffle: Option<&mut Rng>) -> Played {
        let mut cash = self.capital;
        let mut equity = self.capital;
        let mut open: Vec<Position> = Vec::new();
        let mut out = Played { curve: Vec::with_capacity(days.len()), ..Default::default() };
        let mut order = Vec::new();

        for &day in days {
            order.clear();
            order.extend_from_slice(by_day.get(&day).map_or(&[][..], |v| v));
            if let Some(rng) = shuffle.as_deref_mut() {
                rng.shuffle(&mut order);
            }
            for &i in &order {
                let c = &self.candidates[i];
                out.signals += 1;
                if open.len() >= self.max_positions || open.iter().any(|p| self.candidates[p.candidate].ticker == c.ticker) {
                    out.skipped_full += 1;
                    continue;
                }
                let budget = (equity / self.max_positions as f64).min(cash);
                let shares = (budget / (c.price * (1.0 + BUY_COST)) / LOT).floor() * LOT;
                if shares < LOT {
                    out.skipped_cash += 1;
                    continue;
                }
                let paid = shares * c.price * (1.0 + BUY_COST);
                cash -= paid;
                out.costs += shares * c.price * BUY_COST;
                open.push(Position { candidate: i, shares, paid, last: c.price, cursor: 0 });
            }
            for p in &mut open {
                let path = &self.candidates[p.candidate].path;
                while let Some((_, close)) = path.get(p.cursor).filter(|(d, _)| *d <= day) {
                    (p.last, p.cursor) = (*close, p.cursor + 1);
                }
            }
            let (sold, kept): (Vec<Position>, Vec<Position>) =
                open.into_iter().partition(|p| self.candidates[p.candidate].exit == Some(day));
            open = kept;
            for p in sold {
                let received = p.shares * p.last * (1.0 - SELL_COST);
                cash += received;
                out.costs += p.shares * p.last * SELL_COST;
                out.trades.push(trade(&self.candidates[p.candidate], &p, received));
            }
            let invested: f64 = open.iter().map(|p| p.shares * p.last).sum();
            equity = cash + invested;
            out.exposure += invested / equity;
            out.curve.push((day, equity));
        }
        for p in &open {
            out.trades.push(trade(&self.candidates[p.candidate], p, p.shares * p.last * (1.0 - SELL_COST)));
        }
        out
    }

    /// Rentang hasil dari `SPREAD_RUNS` percobaan dengan urutan sinyal acak. Selalu sama untuk data yang sama.
    fn spread(&self, days: &[i32], by_day: &BTreeMap<i32, Vec<usize>>, ihsg: Option<&[(i32, f64)]>) -> SimSpreadDto {
        let ihsg_return = ihsg.and_then(|c| c.last()).map(|p| (p.1 / self.capital - 1.0) * 100.0);
        let (mut returns, mut drawdowns) = (Vec::with_capacity(SPREAD_RUNS), Vec::with_capacity(SPREAD_RUNS));
        for run in 0..SPREAD_RUNS {
            let mut rng = Rng::new(run as u64);
            let played = self.play(days, by_day, Some(&mut rng));
            returns.push((played.curve.last().map_or(self.capital, |p| p.1) / self.capital - 1.0) * 100.0);
            drawdowns.push(drawdown(&played.curve).pct);
        }
        let beat = ihsg_return.map(|i| returns.iter().filter(|r| **r > i).count() as f64 / SPREAD_RUNS as f64 * 100.0);
        returns.sort_by(f64::total_cmp);
        drawdowns.sort_by(f64::total_cmp);
        let at = |v: &[f64], q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
        SimSpreadDto {
            runs: SPREAD_RUNS,
            return_p10: at(&returns, 0.1),
            return_median: at(&returns, 0.5),
            return_p90: at(&returns, 0.9),
            drawdown_median: at(&drawdowns, 0.5),
            drawdown_p10: at(&drawdowns, 0.1),
            beat_ihsg: beat,
        }
    }
}

#[derive(Default)]
struct Played {
    curve: Vec<(i32, f64)>,
    trades: Vec<SimTradeDto>,
    signals: usize,
    skipped_full: usize,
    skipped_cash: usize,
    costs: f64,
    exposure: f64,
}

/// Pembangkit acak kecil (xorshift) supaya hasilnya bisa diulang tanpa dependensi tambahan.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn shuffle(&mut self, v: &mut [usize]) {
        for i in (1..v.len()).rev() {
            v.swap(i, (self.next() % (i as u64 + 1)) as usize);
        }
    }
}

fn empty(capital: f64) -> SimulationDto {
    SimulationDto {
        from: String::new(),
        to: String::new(),
        capital,
        final_equity: capital,
        total_return: 0.0,
        cagr: 0.0,
        drawdown: DrawdownDto::default(),
        ihsg_return: None,
        ihsg_drawdown: None,
        signals: 0,
        skipped_full: 0,
        skipped_cash: 0,
        exposure: 0.0,
        costs: 0.0,
        spread: None,
        curve: vec![],
        yearly: vec![],
        trades: vec![],
    }
}

fn trade(c: &Candidate, p: &Position, received: f64) -> SimTradeDto {
    let sold = c.exit.filter(|_| p.cursor >= c.path.len());
    SimTradeDto {
        ticker: c.ticker.clone(),
        entry_date: format_day(c.entry),
        entry_price: c.price,
        exit_date: sold.map(format_day),
        exit_price: p.last,
        lots: (p.shares / LOT) as u64,
        ret: (received / p.paid - 1.0) * 100.0,
        profit: received - p.paid,
    }
}

/// Nilai `capital` kalau dibelikan IHSG pada hari pertama, per hari simulasi. Hari tanpa data memakai
/// penutupan sebelumnya. `None` kalau IHSG tidak punya data di hari pertama.
fn index_curve(ihsg: &[(i32, f64)], days: &[i32], capital: f64) -> Option<Vec<(i32, f64)>> {
    let closes: BTreeMap<i32, f64> = ihsg.iter().copied().filter(|(_, c)| c.is_finite() && *c > 0.0).collect();
    let at = |d: i32| closes.range(..=d).next_back().map(|(_, c)| *c);
    let base = at(days[0])?;
    Some(days.iter().map(|d| (*d, at(*d).unwrap_or(base) / base * capital)).collect())
}

fn drawdown(curve: &[(i32, f64)]) -> DrawdownDto {
    let mut worst = DrawdownDto::default();
    let mut worst_peak = None;
    let mut peak = curve.first().copied().unwrap_or_default();
    for &(day, value) in curve {
        if value > peak.1 {
            peak = (day, value);
        }
        let pct = (value / peak.1 - 1.0) * 100.0;
        if pct < worst.pct {
            worst = DrawdownDto { pct, peak: format_day(peak.0), trough: format_day(day), recovered: None };
            worst_peak = Some(peak);
        }
    }
    if let Some((peak_day, level)) = worst_peak {
        let trough = curve.iter().position(|(d, _)| format_day(*d) == worst.trough).unwrap_or(0);
        worst.recovered = curve[trough..].iter().find(|(d, v)| *d > peak_day && *v >= level).map(|(d, _)| format_day(*d));
    }
    worst
}

/// Perubahan per tahun kalender, dari penutupan terakhir tahun sebelumnya (atau modal awal).
fn yearly(curve: &[(i32, f64)], ihsg: Option<&[(i32, f64)]>, capital: f64) -> Vec<SimYearDto> {
    let mut out: Vec<SimYearDto> = Vec::new();
    let (mut base, mut ihsg_base) = (capital, capital);
    for (i, (day, value)) in curve.iter().enumerate() {
        let year = year_of(*day);
        let last_of_year = curve.get(i + 1).is_none_or(|(next, _)| year_of(*next) != year);
        if !last_of_year {
            continue;
        }
        let index = ihsg.map(|c| c[i].1);
        out.push(SimYearDto {
            year,
            ret: (value / base - 1.0) * 100.0,
            ihsg: index.map(|v| (v / ihsg_base - 1.0) * 100.0),
        });
        base = *value;
        ihsg_base = index.unwrap_or(ihsg_base);
    }
    out
}
#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use shared::{Comparator, Condition, Indicator, Operand, ScanRequest, SimExit, SimulationRequest};

    use super::*;
    use crate::MarketRegime;
    use crate::testutil::*;

    fn above(value: f64) -> ScanRequest {
        ScanRequest::new(vec![Condition::new(Operand::indicator(Indicator::Close), Comparator::Gt, Operand::constant(value))])
    }

    fn request(rules: ScanRequest, max_positions: u32, exit: SimExit) -> SimulationRequest {
        SimulationRequest { rules, capital: 100_000_000.0, max_positions, exit }
    }

    fn run(req: SimulationRequest, prices: &DataFrame, ihsg: &[(i32, f64)]) -> SimulationDto {
        let mut sim = Simulation::new(req, MarketRegime::default(), HashMap::new(), None).unwrap();
        sim.add(prices).unwrap();
        sim.finish(ihsg)
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "{a} != {b}");
    }

    /// 250 hari di 100, lalu melompat ke 200 dan naik 2 per hari.
    fn jump() -> Vec<f64> {
        (0..300).map(|i| if i < 250 { 100.0 } else { 200.0 + 2.0 * f64::from(i - 250) }).collect()
    }

    #[test]
    fn buys_whole_lots_next_open_and_sells_after_holding() {
        let d = run(request(above(150.0), 1, SimExit::Hold { days: 5 }), &closes(&[("JUMP", jump())]), &[]);
        assert_eq!(d.trades.len(), 1);
        let t = &d.trades[0];
        // Sinyal hari ke-250; beli di open hari 251 (202), jual di close hari 255 (210).
        assert_eq!((t.entry_price, t.exit_price), (202.0, 210.0));
        // Lot terbanyak yang muat termasuk biaya beli 0,15%: 100 juta / (202 × 1,0015 × 100) = 4.943 lot.
        assert_eq!(t.lots, 4943);
        let shares = 494_300.0;
        let cost = shares * 202.0 * 0.0015 + shares * 210.0 * 0.0025;
        near(t.profit, shares * 8.0 - cost);
        near(d.costs, cost);
        near(d.final_equity, 100_000_000.0 + t.profit);
        near(d.total_return, t.profit / 1e6);
        assert_eq!(t.exit_date.as_deref(), Some(format_day(BASE_DAY + 255).as_str()));
        assert_eq!((d.signals, d.skipped_full, d.skipped_cash), (1, 0, 0));
        assert_eq!(d.from, format_day(BASE_DAY + WARMUP as i32), "dimulai setelah indikator terisi");
    }

    #[test]
    fn positions_share_capital_and_extra_signals_are_skipped() {
        let prices = closes(&[("AAAA", jump()), ("BBBB", jump()), ("CCCC", jump())]);
        let d = run(request(above(150.0), 2, SimExit::Hold { days: 20 }), &prices, &[]);
        assert_eq!((d.signals, d.trades.len(), d.skipped_full), (3, 2, 1));
        // Modal dibagi dua: tiap posisi sekitar 50 juta.
        assert!(d.trades.iter().all(|t| (t.lots * 100) as f64 * t.entry_price < 50_000_000.0));
        assert!(d.trades.iter().all(|t| (t.lots * 100) as f64 * t.entry_price > 49_500_000.0));
        assert!(d.exposure > 0.0 && d.exposure < 100.0);
    }

    #[test]
    fn more_liquid_stocks_are_bought_first() {
        let thin = closes_volumes(&[("THIN", jump(), vec![1_000.0; 300]), ("DEEP", jump(), vec![1e7; 300])]);
        let d = run(request(above(150.0), 1, SimExit::Hold { days: 20 }), &thin, &[]);
        assert_eq!(d.trades[0].ticker, "DEEP");
    }

    #[test]
    fn trailing_stop_sells_after_a_drop() {
        // Naik sampai hari ke-270, lalu turun 5% per hari.
        let prices: Vec<f64> = (0..300)
            .map(|i| match i {
                i if i < 250 => 100.0,
                i if i <= 270 => 200.0 + 2.0 * f64::from(i - 250),
                i => 240.0 * 0.95f64.powi(i - 270),
            })
            .collect();
        let d = run(request(above(150.0), 1, SimExit::Trailing), &closes(&[("PEAK", prices)]), &[]);
        let t = &d.trades.last().unwrap();
        let exit = t.exit_date.clone().unwrap();
        assert!(exit > format_day(BASE_DAY + 270) && exit < format_day(BASE_DAY + 280), "{exit}");
    }

    #[test]
    fn open_position_at_the_end_is_valued_at_last_close() {
        let d = run(request(above(150.0), 1, SimExit::Hold { days: 20 }), &closes(&[("JUMP", jump()[..260].to_vec())]), &[]);
        let t = &d.trades[0];
        assert_eq!((t.exit_date.clone(), t.exit_price), (None, 218.0));
        near(d.final_equity, d.curve.last().unwrap().equity);
    }

    #[test]
    fn drawdown_and_ihsg_comparison() {
        // Naik ke 200, turun ke 150, lalu kembali ke 250.
        let path: Vec<f64> = (0..300)
            .map(|i| match i {
                i if i < 250 => 100.0,
                i if i < 260 => 200.0,
                i if i < 270 => 150.0,
                _ => 250.0,
            })
            .collect();
        let ihsg: Vec<(i32, f64)> = (0..300).map(|i| (BASE_DAY + i, 1000.0 + f64::from(i))).collect();
        let d = run(request(above(120.0), 1, SimExit::Hold { days: 20 }), &closes(&[("SWNG", path)]), &ihsg);
        assert!(d.drawdown.pct < -24.0 && d.drawdown.pct > -26.0, "{:?}", d.drawdown);
        assert_eq!(d.drawdown.trough, format_day(BASE_DAY + 260));
        assert_eq!(d.drawdown.recovered, Some(format_day(BASE_DAY + 270)));
        // IHSG dari 1200 (hari ke-200) ke 1299.
        near(d.ihsg_return.unwrap(), (1299.0 / 1200.0 - 1.0) * 100.0);
        assert_eq!(d.ihsg_drawdown.as_ref().unwrap().pct, 0.0);
        assert_eq!(d.curve.len(), 100);
        assert_eq!(d.yearly.iter().map(|y| y.year).collect::<Vec<_>>(), [2025]);
    }

    #[test]
    fn same_stock_is_not_bought_twice() {
        // Aturan terpenuhi, gagal sehari, lalu terpenuhi lagi selagi posisi pertama masih dipegang.
        let mut p = jump();
        p[255] = 140.0;
        let d = run(request(above(150.0), 3, SimExit::Hold { days: 20 }), &closes(&[("JUMP", p)]), &[]);
        assert_eq!((d.signals, d.trades.len(), d.skipped_full), (2, 1, 1));
    }

    #[test]
    fn rejects_invalid_parameters() {
        let new = |f: fn(&mut SimulationRequest)| {
            let mut r = request(above(1.0), 5, SimExit::Hold { days: 20 });
            f(&mut r);
            Simulation::new(r, MarketRegime::default(), HashMap::new(), None).err()
        };
        assert!(new(|_| ()).is_none());
        assert!(matches!(new(|r| r.capital = 10.0), Some(CoreError::Invalid(_))));
        assert!(matches!(new(|r| r.capital = f64::NAN), Some(CoreError::Invalid(_))));
        assert!(matches!(new(|r| r.max_positions = 0), Some(CoreError::Invalid(_))));
        assert!(matches!(new(|r| r.max_positions = 21), Some(CoreError::Invalid(_))));
        assert!(matches!(new(|r| r.exit = SimExit::Hold { days: 7 }), Some(CoreError::Invalid(_))));
        assert!(matches!(new(|r| r.rules.conditions.clear()), Some(CoreError::Invalid(_))));
    }

    #[test]
    fn batches_give_the_same_result_as_one_frame() {
        let (a, b) = (("JUMP", jump()), ("WAVE", wave(300, 140.0, 20.0, 0.1)));
        let req = request(above(150.0), 2, SimExit::Trailing);
        let whole = run(req.clone(), &closes(&[a.clone(), b.clone()]), &[]);
        let mut sim = Simulation::new(req, MarketRegime::default(), HashMap::new(), None).unwrap();
        sim.add(&closes(&[a])).unwrap();
        sim.add(&closes(&[b])).unwrap();
        assert!(whole.trades.len() > 2);
        assert_eq!(sim.finish(&[]), whole);
    }

    #[test]
    fn random_order_shows_how_much_luck_matters() {
        // Tiga saham memberi sinyal di hari yang sama, tapi hanya satu posisi: hasilnya tergantung yang dibeli.
        let gain = |rate: f64| -> Vec<f64> { (0..300).map(|i| if i < 250 { 100.0 } else { 200.0 * rate.powi(i - 250) }).collect() };
        let prices = closes(&[("AAAA", gain(1.01)), ("BBBB", gain(0.995)), ("CCCC", gain(1.0))]);
        let d = run(request(above(150.0), 1, SimExit::Hold { days: 20 }), &prices, &[]);
        let s = d.spread.clone().unwrap();
        assert_eq!(s.runs, SPREAD_RUNS);
        assert!(s.return_p10 < 0.0 && s.return_p90 > 10.0, "{s:?}");
        assert!(s.return_p10 <= s.return_median && s.return_median <= s.return_p90);
        assert!(s.drawdown_p10 <= s.drawdown_median);
        assert_eq!(s.beat_ihsg, None, "tanpa data IHSG");
        assert_eq!(run(request(above(150.0), 1, SimExit::Hold { days: 20 }), &prices, &[]).spread, Some(s), "selalu sama");

        let alone = run(request(above(150.0), 1, SimExit::Hold { days: 20 }), &closes(&[("AAAA", gain(1.01))]), &[]);
        assert_eq!(alone.spread, None, "tidak ada sinyal terlewat");
    }
}
