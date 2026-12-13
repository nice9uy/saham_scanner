//! Simulasi Modal: menjalankan satu aturan Scanner dengan modal dan jumlah posisi terbatas.

use serde::{Deserialize, Serialize};

use crate::ScanRequest;

/// Cara menjual posisi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SimExit {
    /// Jual di penutupan hari bursa ke-`days` setelah sinyal.
    Hold { days: u32 },
    /// Jual saat penutupan di bawah high tertinggi sejak beli − 3 × ATR 22, paling lama 60 hari.
    Trailing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimulationRequest {
    pub rules: ScanRequest,
    /// Modal awal dalam rupiah.
    pub capital: f64,
    /// Jumlah saham yang boleh dipegang bersamaan. Modal dibagi rata ke setiap posisi.
    pub max_positions: u32,
    pub exit: SimExit,
}

impl SimulationRequest {
    pub const MIN_CAPITAL: f64 = 1_000_000.0;
    pub const MAX_CAPITAL: f64 = 1e13;
    pub const MAX_POSITIONS: u32 = 20;
    pub const HOLD_DAYS: [u32; 3] = [5, 10, 20];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimPointDto {
    pub date: String,
    /// Nilai modal (uang tunai + posisi pada penutupan).
    pub equity: f64,
    /// Nilai modal yang sama kalau dibelikan IHSG di hari pertama; `None` kalau data IHSG tidak ada.
    pub ihsg: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimYearDto {
    pub year: i32,
    /// Perubahan nilai modal sepanjang tahun itu, dalam persen.
    pub ret: f64,
    pub ihsg: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimTradeDto {
    pub ticker: String,
    pub entry_date: String,
    pub entry_price: f64,
    /// `None` = masih dipegang di akhir simulasi, dinilai dengan penutupan terakhir.
    pub exit_date: Option<String>,
    pub exit_price: f64,
    pub lots: u64,
    /// Setelah biaya beli dan jual, dalam persen.
    pub ret: f64,
    /// Untung/rugi dalam rupiah setelah biaya.
    pub profit: f64,
}

/// Penurunan terdalam dari puncak nilai modal.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DrawdownDto {
    /// Dalam persen, negatif.
    pub pct: f64,
    pub peak: String,
    pub trough: String,
    /// Hari nilai modal kembali ke puncak itu; `None` kalau belum pulih.
    pub recovered: Option<String>,
}

/// Hasil kalau sinyal pada hari yang sama diambil dalam urutan acak. Saat posisi sering penuh, sinyal
/// yang kebetulan diambil sangat menentukan hasil; rentang ini menunjukkan seberapa besar pengaruhnya.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimSpreadDto {
    pub runs: usize,
    /// Hasil total (persen): 10% terburuk, tengah, dan 10% terbaik.
    pub return_p10: f64,
    pub return_median: f64,
    pub return_p90: f64,
    /// Penurunan terdalam (persen, negatif): tengah, dan batas 10% terburuk.
    pub drawdown_median: f64,
    pub drawdown_p10: f64,
    /// Persen percobaan yang hasilnya mengalahkan IHSG.
    pub beat_ihsg: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimulationDto {
    pub from: String,
    pub to: String,
    pub capital: f64,
    pub final_equity: f64,
    /// Persen sepanjang simulasi.
    pub total_return: f64,
    /// Rata-rata pertumbuhan per tahun, dalam persen.
    pub cagr: f64,
    pub drawdown: DrawdownDto,
    pub ihsg_return: Option<f64>,
    pub ihsg_drawdown: Option<DrawdownDto>,
    /// Sinyal yang muncul selama simulasi.
    pub signals: usize,
    /// Sinyal yang tidak dibeli karena semua posisi terisi.
    pub skipped_full: usize,
    /// Sinyal yang tidak dibeli karena uangnya tidak cukup untuk satu lot.
    pub skipped_cash: usize,
    /// Rata-rata porsi modal yang terpakai di saham, dalam persen.
    pub exposure: f64,
    /// Total biaya beli dan jual dalam rupiah.
    pub costs: f64,
    /// `None` kalau tidak ada sinyal yang terlewat, jadi urutannya tidak berpengaruh.
    pub spread: Option<SimSpreadDto>,
    pub curve: Vec<SimPointDto>,
    pub yearly: Vec<SimYearDto>,
    /// Terbaru lebih dulu.
    pub trades: Vec<SimTradeDto>,
}
