//! Portofolio pribadi: transaksi, posisi, dan perhitungan jumlah lot.

use serde::{Deserialize, Serialize};

use crate::SignalLevel;

pub const LOT: f64 = 100.0;
/// Perkiraan biaya broker; jual termasuk pajak penjualan 0,1%.
pub const BUY_FEE_PCT: f64 = 0.15;
pub const SELL_FEE_PCT: f64 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TradeSide {
    Buy,
    Sell,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewTradeDto {
    pub ticker: String,
    pub side: TradeSide,
    /// `YYYY-MM-DD`
    pub date: String,
    pub lots: i32,
    /// Harga per saham pada tanggal transaksi.
    pub price: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TradeDto {
    pub id: i64,
    pub ticker: String,
    pub side: TradeSide,
    pub date: String,
    pub lots: i32,
    pub price: f64,
    /// Untung/rugi setelah biaya; hanya untuk penjualan.
    pub pnl: Option<f64>,
    pub pnl_pct: Option<f64>,
}

/// Urutannya sekaligus urutan tampil: yang paling mendesak lebih dulu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PositionStatus {
    /// Penutupan terakhir di bawah trailing stop.
    Exit,
    /// Rating Sell/Best Sell, atau trailing stop pernah tembus sejak beli.
    Warn,
    Hold,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PositionDto {
    pub ticker: String,
    pub name: String,
    pub status: PositionStatus,
    /// Jumlah saham dan harga rata-rata setelah disesuaikan dengan split sejak transaksi.
    pub shares: f64,
    pub avg_price: f64,
    /// Tanggal beli pertama sejak posisi ini dibuka.
    pub opened: String,
    pub close: f64,
    pub change_pct: Option<f64>,
    pub value: f64,
    /// Untung/rugi kalau dijual di penutupan terakhir, setelah biaya.
    pub pnl: f64,
    pub pnl_pct: f64,
    /// Perubahan IHSG untuk uang dan tanggal beli yang sama.
    pub ihsg_pct: Option<f64>,
    /// Trailing stop sejak tanggal beli; `None` kalau riwayat harganya terlalu pendek.
    pub stop: Option<f64>,
    /// Hari pertama penutupan di bawah trailing stop sejak beli.
    pub stop_hit: Option<String>,
    pub signal: Option<SignalLevel>,
    pub split_adjusted: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PortfolioDto {
    pub positions: Vec<PositionDto>,
    /// Terbaru lebih dulu.
    pub trades: Vec<TradeDto>,
    /// Modal posisi yang masih dipegang, termasuk biaya beli.
    pub invested: f64,
    pub value: f64,
    pub open_pnl: f64,
    /// Untung/rugi dari saham yang sudah dijual.
    pub realized: f64,
    /// Untung/rugi kalau setiap pembelian dibelikan IHSG di hari yang sama dan dijual bersamaan.
    pub ihsg_pnl: Option<f64>,
}

/// Bahan menghitung jumlah lot untuk pembelian baru.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TradePlanDto {
    pub ticker: String,
    pub name: String,
    pub price: f64,
    /// Jarak trailing stop dari harga beli (3 × ATR 22), dalam rupiah per saham.
    pub stop_distance: Option<f64>,
    /// Rata-rata nilai transaksi 20 hari.
    pub avg_value: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LotPlan {
    pub lots: i64,
    pub cost: f64,
    /// Rugi kalau dijual di stop, termasuk biaya beli dan jual.
    pub loss: f64,
    /// Jumlahnya dibatasi modal, bukan batas rugi.
    pub capped: bool,
}

/// Lot terbanyak yang ruginya di `stop` tidak melebihi `risk_pct` persen dari `capital`.
pub fn lots_for_risk(capital: f64, risk_pct: f64, price: f64, stop: f64) -> Option<LotPlan> {
    let valid = [capital, risk_pct, price, stop].iter().all(|v| v.is_finite()) && capital > 0.0 && risk_pct > 0.0 && price > stop && price > 0.0;
    if !valid {
        return None;
    }
    // Harga tidak bisa turun di bawah nol.
    let stop = stop.max(0.0);
    let cost_per_lot = LOT * price * (1.0 + BUY_FEE_PCT / 100.0);
    let loss_per_lot = cost_per_lot - LOT * stop * (1.0 - SELL_FEE_PCT / 100.0);
    let (by_risk, by_capital) = ((capital * risk_pct / 100.0 / loss_per_lot).floor(), (capital / cost_per_lot).floor());
    let lots = by_risk.min(by_capital);
    Some(LotPlan { lots: lots as i64, cost: lots * cost_per_lot, loss: lots * loss_per_lot, capped: by_capital < by_risk })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lots_follow_the_loss_limit() {
        // Rugi per saham: 1000 − 900 + biaya (1,5 + 2,25) = 103,75. Batas rugi 1 jt → 96,38 lot.
        let p = lots_for_risk(100e6, 1.0, 1000.0, 900.0).unwrap();
        assert_eq!((p.lots, p.capped), (96, false));
        assert!(p.loss <= 1e6 && p.loss > 0.98e6, "{p:?}");
        assert_eq!(p.cost, 96.0 * 100.0 * 1000.0 * 1.0015);
    }

    #[test]
    fn lots_never_cost_more_than_the_capital() {
        let p = lots_for_risk(10e6, 5.0, 1000.0, 990.0).unwrap();
        assert!(p.capped && p.cost <= 10e6);
        assert_eq!(p.lots, 99, "100 lot = 10 jt belum termasuk biaya");
        // Modal terlalu kecil untuk satu lot.
        assert_eq!(lots_for_risk(50_000.0, 1.0, 1000.0, 900.0).unwrap().lots, 0);
    }

    #[test]
    fn rejects_numbers_that_make_no_sense() {
        for (c, r, p, s) in [(0.0, 1.0, 100.0, 90.0), (1e6, 0.0, 100.0, 90.0), (1e6, 1.0, 100.0, 100.0), (1e6, 1.0, 0.0, -1.0), (f64::NAN, 1.0, 100.0, 90.0)] {
            assert_eq!(lots_for_risk(c, r, p, s), None);
        }
        // Saham murah yang sangat bergejolak: stop di bawah nol berarti bisa rugi seluruhnya.
        assert!(lots_for_risk(1e6, 1.0, 60.0, -5.0).unwrap().loss <= 1e4);
    }
}
