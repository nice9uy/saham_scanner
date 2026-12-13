//! Peringatan setelah update data harian.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertKind {
    /// Scan yang diikuti mendapat saham baru.
    Scan,
    /// Penutupan posisi di bawah trailing stop.
    Exit,
    /// Posisi mendapat rating Sell atau Best Sell.
    Warn,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlertDto {
    pub id: i64,
    /// Tanggal data yang memicu peringatan, `YYYY-MM-DD`.
    pub date: String,
    pub kind: AlertKind,
    /// Nama scan, atau kode saham untuk peringatan posisi.
    pub title: String,
    pub message: String,
    pub tickers: Vec<String>,
    pub read: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AlertsDto {
    /// Terbaru lebih dulu.
    pub alerts: Vec<AlertDto>,
    pub unread: u64,
    /// Id scan tersimpan yang diikuti akun ini.
    pub followed: Vec<i64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadDto {
    pub unread: u64,
}
