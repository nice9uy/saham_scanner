//! Uji historis aliran dana asing: setelah asing membeli (atau menjual) bersih dalam porsi besar,
//! apakah sahamnya mengalahkan saham lain pada hari yang sama? Cara menghitungnya sama dengan Uji
//! Strategi.

use polars::prelude::*;
use shared::StrategyDto;

use crate::CoreError;
use crate::frame::{columns, sorted};
use crate::presets::LIQUID_MIN_VALUE;
use crate::strategy::Edge;

/// Kolom nilai beli bersih asing hari itu dalam rupiah; null kalau datanya tidak ada.
pub const FOREIGN_NET_COL: &str = "foreign_net";
/// Kolom nilai transaksi hari itu dalam rupiah, dari harga mentah. `close` di DataFrame sudah
/// disesuaikan dengan dividen, jadi `close × volume` terlalu kecil untuk tanggal lama.
pub const TURNOVER_COL: &str = "turnover";

/// Beli (atau jual) bersih asing minimal sebesar ini dari seluruh nilai transaksi, dalam persen.
pub const HEAVY_SHARE: f64 = 10.0;
/// Hari untuk rata-rata nilai transaksi yang menentukan saham likuid.
const LIQUID_DAYS: usize = 20;

/// Geseran terpendek untuk plasebo: lebih panjang dari jendela aturan ditambah lama pegang (20 + 20 hari).
const MIN_SHIFT: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForeignRule {
    /// Jumlah hari bursa yang dijumlahkan.
    pub days: usize,
    /// `true`: beli bersih besar; `false`: jual bersih besar.
    pub buying: bool,
}

/// Aturan yang diuji. Sengaja sedikit dan ditetapkan sebelum datanya dilihat: makin banyak variasi
/// dicoba, makin besar peluang salah satunya tampak bagus hanya karena kebetulan.
pub const RULES: [ForeignRule; 4] = [
    ForeignRule { days: 5, buying: true },
    ForeignRule { days: 20, buying: true },
    ForeignRule { days: 5, buying: false },
    ForeignRule { days: 20, buying: false },
];

#[derive(Debug, Clone, PartialEq)]
pub struct ForeignResult {
    pub rule: ForeignRule,
    pub result: StrategyDto,
}

/// Beli bersih asing sebagai persen dari nilai transaksi, dijumlahkan sepanjang `net`. Hanya hari yang
/// datanya ada yang dihitung; `None` kalau kurang dari 80% harinya punya data.
pub fn net_share(net: &[Option<f64>], turnover: &[f64]) -> Option<f64> {
    let (mut sum, mut total, mut known) = (0.0, 0.0, 0);
    for (n, value) in net.iter().zip(turnover) {
        if let Some(n) = n {
            sum += n;
            total += value;
            known += 1;
        }
    }
    (known * 5 >= net.len() * 4 && total > 0.0).then(|| sum / total * 100.0)
}

/// Mengumpulkan hasil per kelompok saham supaya seluruh riwayat tidak perlu dimuat sekaligus.
#[derive(Default)]
pub struct ForeignTest {
    edges: [Edge; RULES.len()],
}

impl ForeignTest {
    /// Menambahkan satu kelompok saham: kolom harga ditambah `FOREIGN_NET_COL` dan `TURNOVER_COL`.
    /// Seluruh riwayat satu ticker harus ada dalam satu panggilan.
    pub fn add(&mut self, prices: &DataFrame) -> Result<(), CoreError> {
        self.add_shifted(prices, 0)
    }

    fn add_shifted(&mut self, prices: &DataFrame, shift: usize) -> Result<(), CoreError> {
        if prices.height() == 0 {
            return Ok(());
        }
        let df = sorted(prices)?;
        let cols = columns(&df)?;
        let mut net: Vec<Option<f64>> = df.column(FOREIGN_NET_COL)?.f64()?.iter().collect();
        let turnover: Vec<f64> = df.column(TURNOVER_COL)?.f64()?.iter().map(|v| v.unwrap_or(0.0)).collect();
        for g in &cols.groups {
            if shift > 0 {
                // Yang digeser porsinya, bukan rupiahnya, supaya sesuai dengan nilai transaksi di hari barunya.
                let shares: Vec<Option<f64>> =
                    g.clone().map(|t| net[t].filter(|_| turnover[t] > 0.0).map(|n| n / turnover[t])).collect();
                for (t, share) in g.clone().zip(shifted(&shares, shift)) {
                    net[t] = share.map(|s| s * turnover[t]);
                }
            }
            let liquid = |t: usize| {
                turnover[t + 1 - LIQUID_DAYS..=t].iter().sum::<f64>() / LIQUID_DAYS as f64 >= LIQUID_MIN_VALUE
            };
            for (rule, edge) in RULES.iter().zip(&mut self.edges) {
                // `None` = datanya tidak cukup, bukan "tidak memenuhi aturan".
                let hit = |t: usize| {
                    let days = t + 1 - rule.days..=t;
                    net_share(&net[days.clone()], &turnover[days])
                        .map(|share| if rule.buying { share >= HEAVY_SHARE } else { share <= -HEAVY_SHARE })
                };
                let fresh = |t: usize| hit(t) == Some(true) && hit(t - 1) == Some(false);
                edge.add(&cols, g.start + LIQUID_DAYS..g.end, &|t| liquid(t) && hit(t).is_some(), &fresh);
            }
        }
        Ok(())
    }

    pub fn finish(self) -> Vec<ForeignResult> {
        RULES.into_iter().zip(self.edges).map(|(rule, edge)| ForeignResult { rule, result: edge.finish() }).collect()
    }
}

/// Memutar deret ke depan sejauh `shift` hari; yang keluar di ujung masuk lagi dari awal. Untuk riwayat
/// pendek geserannya disesuaikan supaya selalu minimal `MIN_SHIFT` hari dari posisi asli. Riwayat yang
/// terlalu pendek untuk itu dikosongkan.
fn shifted(values: &[Option<f64>], shift: usize) -> Vec<Option<f64>> {
    let mut out = values.to_vec();
    if shift == 0 {
        return out;
    }
    if out.len() < 2 * MIN_SHIFT {
        return vec![None; out.len()];
    }
    let choices = out.len() - 2 * MIN_SHIFT + 1;
    out.rotate_right(MIN_SHIFT + shift.saturating_sub(MIN_SHIFT) % choices);
    out
}

/// Seberapa sering kebetulan menghasilkan selisih sebesar `real`, per aturan dan horizon (0–1). Arus asing
/// digeser waktunya sebanyak `runs` kali dengan jarak berbeda: pola dan kaitannya antar saham tetap sama,
/// tapi hubungannya dengan harga putus. Batas `margin` mengandaikan bulan yang berbeda tidak saling
/// terkait, jadi cenderung terlalu sempit; perbandingan ini tidak memerlukan andaian itu.
/// Seluruh riwayat satu ticker harus ada dalam satu DataFrame di `frames`.
pub fn chance(
    frames: &[DataFrame],
    real: &[ForeignResult],
    runs: usize,
) -> Result<Vec<Vec<Option<f64>>>, CoreError> {
    let mut longest = 0;
    for df in frames {
        longest = longest.max(columns(&sorted(df)?)?.groups.iter().map(|g| g.len()).max().unwrap_or(0));
    }
    let room = longest.saturating_sub(2 * MIN_SHIFT);
    let mut luckier: Vec<Vec<usize>> = real.iter().map(|r| vec![0; r.result.all.len()]).collect();
    for i in 0..runs {
        let mut test = ForeignTest::default();
        for df in frames {
            test.add_shifted(df, MIN_SHIFT + i * room / runs)?;
        }
        for (count, (fake, real)) in luckier.iter_mut().zip(test.finish().iter().zip(real)) {
            for (k, count) in count.iter_mut().enumerate() {
                if let (Some(fake), Some(real)) = (fake.result.all[k].edge, real.result.all[k].edge) {
                    *count += usize::from(if real > 0.0 { fake >= real } else { fake <= real });
                }
            }
        }
    }
    Ok(luckier
        .iter()
        .zip(real)
        .map(|(counts, real)| {
            let share = |(n, s): (&usize, &shared::StrategyStatsDto)| s.edge.map(|_| (n + 1) as f64 / (runs + 1) as f64);
            counts.iter().zip(&real.result.all).map(share).collect()
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    /// Menambahkan kolom asing: `net` dan nilai transaksi per baris, berurutan seperti di `df`.
    fn with_flow(mut df: DataFrame, net: Vec<Option<f64>>, turnover: Vec<f64>) -> DataFrame {
        df.with_column(Column::new(FOREIGN_NET_COL.into(), net)).unwrap();
        df.with_column(Column::new(TURNOVER_COL.into(), turnover)).unwrap();
        df
    }

    fn near(a: Option<f64>, b: f64) {
        assert!(a.is_some_and(|a| (a - b).abs() < 1e-6), "{a:?} != {b}");
    }

    const DAYS: usize = 120;
    const VALUE: f64 = 10e9;

    /// BUYS diborong asing mulai hari ke-60 lalu naik 1% per hari; REST datar tanpa arus asing.
    fn bought(flow_from: usize) -> DataFrame {
        let rising: Vec<f64> = (0..DAYS).map(|i| 100.0 * 1.01f64.powi((i as i32 - 60).max(0))).collect();
        let net = (0..DAYS * 2)
            .map(|i| match i {
                i if i < flow_from => None,
                i if (60..DAYS).contains(&i) => Some(0.5 * VALUE),
                _ => Some(0.0),
            })
            .collect();
        let prices = [("BUYS", rising), ("REST", vec![100.0; DAYS])].map(|(t, c)| {
            let v = c.iter().map(|c| VALUE / c).collect();
            (t, c, v)
        });
        with_flow(closes_volumes(&prices), net, vec![VALUE; DAYS * 2])
    }

    fn run(df: &DataFrame) -> Vec<ForeignResult> {
        let mut t = ForeignTest::default();
        t.add(df).unwrap();
        t.finish()
    }

    fn find(results: &[ForeignResult], days: usize, buying: bool) -> &shared::StrategyDto {
        &results.iter().find(|r| r.rule == ForeignRule { days, buying }).unwrap().result
    }

    #[test]
    fn heavy_buying_is_one_signal_compared_with_same_day() {
        let r = run(&bought(0));
        assert_eq!(r.len(), RULES.len());
        let d = find(&r, 5, true);
        let s = &d.all[0];
        assert_eq!((d.tickers, s.stats.count), (2, 1), "aturan terpenuhi terus, sinyalnya sekali");
        // Porsi 5 hari mencapai 10% di hari pertama (0,5 / 5), beli di open hari 61, jual di close hari 65.
        let gain = (1.01f64.powi(4) - 1.0) * 100.0;
        near(s.stats.avg, gain);
        near(s.edge, gain / 2.0);
        assert_eq!(find(&r, 5, false).all[0].stats.count, 0);
    }

    #[test]
    fn selling_rule_mirrors_buying() {
        let df = bought(0);
        let net: Vec<Option<f64>> = values(&df, FOREIGN_NET_COL).iter().map(|v| v.map(|x| -x)).collect();
        let r = run(&with_flow(df, net, vec![VALUE; DAYS * 2]));
        assert_eq!(find(&r, 5, false).all[0].stats.count, 1);
        assert_eq!(find(&r, 5, true).all[0].stats.count, 0);
    }

    #[test]
    fn days_without_flow_data_are_not_compared() {
        // Data asing BUYS baru ada dari hari ke-100: hari sebelumnya bukan "nol", tapi tidak diketahui.
        let r = run(&bought(100));
        let d = find(&r, 5, true);
        assert_eq!(d.all[0].stats.count, 0, "porsi sudah besar sejak data pertama, jadi bukan sinyal baru");
        near(net_share(&[None, Some(10.0), Some(10.0), Some(10.0), Some(10.0)], &[100.0; 5]), 10.0);
        assert_eq!(net_share(&[None, None, Some(10.0), Some(10.0), Some(10.0)], &[100.0; 5]), None, "3 dari 5 hari");
        assert_eq!(net_share(&[Some(1.0); 5], &[0.0; 5]), None, "tidak ada transaksi");
    }

    #[test]
    fn illiquid_days_are_skipped() {
        let r = run(&with_flow(bought(0), vec![Some(0.5e6); DAYS * 2], vec![1e6; DAYS * 2]));
        assert_eq!(find(&r, 5, true).tickers, 0);
    }

    #[test]
    fn batches_give_the_same_result_as_one_frame() {
        let df = bought(0);
        let mut t = ForeignTest::default();
        t.add(&df.slice(0, DAYS)).unwrap();
        t.add(&df.slice(DAYS as i64, DAYS)).unwrap();
        assert_eq!(t.finish(), run(&df));
    }

    #[test]
    fn shifting_moves_the_flow_but_not_the_prices() {
        let shares: Vec<Option<f64>> = (0..300).map(|i| Some(f64::from(i))).collect();
        let moved = shifted(&shares, 70);
        assert_eq!((moved[70], moved[0]), (Some(0.0), Some(230.0)), "yang keluar di ujung masuk lagi dari awal");
        assert_eq!(shifted(&shares, 0), shares);
        // Riwayat pendek: gesernya tetap minimal `MIN_SHIFT` hari dari posisi asli, ke depan dan ke belakang.
        for shift in 60..1000 {
            let at = shifted(&shares, shift).iter().position(|v| *v == Some(0.0)).unwrap();
            assert!((MIN_SHIFT..=300 - MIN_SHIFT).contains(&at), "geser {shift} jatuh di {at}");
        }
    }

    #[test]
    fn real_signal_beats_shifted_flow() {
        // Arus asing di BUYS selalu mendahului kenaikan 5 hari; di luar itu harganya datar.
        let n = 600;
        let mut price = vec![100.0];
        for i in 1..n {
            price.push(price[i - 1] * if i % 50 >= 41 && i % 50 < 46 { 1.02 } else { 1.0 });
        }
        let net = (0..n * 2).map(|i| Some(if i < n && i % 50 == 40 { VALUE } else { 0.0 })).collect();
        let volume = |c: &[f64]| c.iter().map(|c| VALUE / c).collect::<Vec<_>>();
        let flat = vec![100.0; n];
        let df = with_flow(
            closes_volumes(&[("BUYS", price.clone(), volume(&price)), ("REST", flat.clone(), volume(&flat))]),
            net,
            vec![VALUE; n * 2],
        );
        let real = run(&df);
        let chance = chance(&[df], &real, 40).unwrap();
        let rule = RULES.iter().position(|r| *r == ForeignRule { days: 5, buying: true }).unwrap();
        assert!(real[rule].result.all[0].edge.unwrap() > 1.0);
        assert!(chance[rule][0].unwrap() < 0.1, "{chance:?}");
        // Tidak ada sinyal jual sama sekali, jadi tidak ada yang bisa dinilai.
        let sell = RULES.iter().position(|r| !r.buying).unwrap();
        assert_eq!(chance[sell][0], None);
    }
}
