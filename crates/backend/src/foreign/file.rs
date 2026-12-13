//! File Ringkasan Saham dari situs IDX (XLSX atau CSV), diunduh sendiri lewat browser.

use std::io::Cursor;

use anyhow::{Context, Result, bail};
use calamine::{Reader, Xlsx};
use chrono::NaiveDate;

use crate::db::foreign::FlowBar;
use crate::db::stocks::StockRecord;

/// Membaca satu file. Tanggalnya dari kolom `date`/`tanggal`, atau dari nama file seperti
/// `Ringkasan Saham-20261211.xlsx`. IDX mencatat transaksi asing dalam lembar, jadi nilainya dikalikan
/// harga penutupan.
pub fn parse(name: &str, data: &[u8]) -> Result<Vec<(String, FlowBar)>> {
    let mut rows = if name.to_lowercase().ends_with(".xlsx") { xlsx_rows(data)? } else { csv_rows(data)? }.into_iter();
    let header: Vec<String> = rows.next().unwrap_or_default().iter().map(|h| h.trim().to_lowercase()).collect();
    let find = |names: &[&str]| header.iter().position(|h| names.contains(&h.as_str()));
    let need = |label: &str, names: &[&str]| find(names).with_context(|| format!("Kolom {label} tidak ada di {name}"));
    let code = need("Kode Saham", &["kode saham", "kode", "code", "ticker", "stock code"])?;
    let close = need("Penutupan", &["penutupan", "close"])?;
    let buy = need("Foreign Buy", &["foreign buy"])?;
    let sell = need("Foreign Sell", &["foreign sell"])?;
    let date_column = find(&["date", "tanggal"]);
    let file_date = date_in(name);
    if date_column.or(file_date.map(|_| 0)).is_none() {
        bail!("{name} tidak punya tanggal: pakai nama file asli dari IDX (misalnya Ringkasan Saham-20261211.xlsx)");
    }

    let mut out = Vec::new();
    for row in rows {
        let cell = |i: usize| row.get(i).map(String::as_str).unwrap_or("");
        let date = match date_column {
            Some(i) => date_in(cell(i)),
            None => file_date,
        };
        let (Some(stock), Some(date), Some(close), Some(buy), Some(sell)) = (
            StockRecord::new(cell(code), "", None, None),
            date,
            number(cell(close)),
            number(cell(buy)),
            number(cell(sell)),
        ) else {
            continue;
        };
        out.push((stock.ticker, FlowBar { date, buy: buy * close, sell: sell * close }));
    }
    if out.is_empty() {
        bail!("{name} tidak berisi data transaksi asing");
    }
    Ok(out)
}

fn csv_rows(data: &[u8]) -> Result<Vec<Vec<String>>> {
    let mut reader = csv::ReaderBuilder::new().flexible(true).has_headers(false).trim(csv::Trim::All).from_reader(data);
    reader.records().map(|r| Ok(r?.iter().map(String::from).collect())).collect()
}

fn xlsx_rows(data: &[u8]) -> Result<Vec<Vec<String>>> {
    let mut book: Xlsx<_> = calamine::open_workbook_from_rs(Cursor::new(data)).context("File XLSX tidak bisa dibaca")?;
    let sheet = book.worksheet_range_at(0).context("File XLSX tidak punya lembar kerja")??;
    Ok(sheet.rows().map(|row| row.iter().map(ToString::to_string).collect()).collect())
}

/// Tanggal `YYYYMMDD` atau `YYYY-MM-DD` pertama di dalam teks.
fn date_in(text: &str) -> Option<NaiveDate> {
    let digits = |len: usize, format: &str| {
        (0..text.len()).filter_map(|i| text.get(i..i + len)).find_map(|s| NaiveDate::parse_from_str(s, format).ok())
    };
    digits(10, "%Y-%m-%d").or_else(|| digits(8, "%Y%m%d"))
}

/// Angka dengan pemisah ribuan koma atau titik. Pemisah tunggal yang diikuti tepat tiga angka dianggap
/// pemisah ribuan.
fn number(text: &str) -> Option<f64> {
    let text = text.trim();
    let decimal = text.rfind([',', '.']).filter(|&i| {
        let separator = &text[i..i + 1];
        text.len() - i - 1 != 3 && text.matches(separator).count() == 1
    });
    let clean: String = text
        .char_indices()
        .filter_map(|(i, c)| if Some(i) == decimal { Some('.') } else { (c != ',' && c != '.').then_some(c) })
        .collect();
    clean.parse().ok().filter(|v: &f64| v.is_finite())
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;
    use crate::db::foreign::FlowBar;

    fn d(m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, day).unwrap()
    }

    #[test]
    fn daily_summary_takes_the_date_from_the_file_name() {
        let csv = "No,Kode Saham,Nama Perusahaan,Penutupan,Volume,Foreign Sell,Foreign Buy\n\
                   1,BBCA,Bank Central Asia Tbk.,\"6,050\",87098600,\"1,000,000\",\"3,000,000\"\n\
                   2,ssia,Surya Semesta,1670,8596500,289600,757600\n\
                   3,KOSG,Tidak Bertransaksi,50,0,0,0\n\
                   ,,,,,,\n";
        let rows = parse("Ringkasan Saham-20261211.csv", csv.as_bytes()).unwrap();
        assert_eq!(rows, [
            ("BBCA".to_string(), FlowBar { date: d(12, 11), buy: 3e6 * 6050.0, sell: 1e6 * 6050.0 }),
            ("SSIA".to_string(), FlowBar { date: d(12, 11), buy: 757_600.0 * 1670.0, sell: 289_600.0 * 1670.0 }),
            ("KOSG".to_string(), FlowBar { date: d(12, 11), buy: 0.0, sell: 0.0 }),
        ]);
    }

    #[test]
    fn reads_xlsx() {
        let rows = parse("Ringkasan Saham-20261211.xlsx", include_bytes!("../../tests/fixtures/ringkasan_saham.xlsx")).unwrap();
        assert_eq!(rows, [("BBCA".to_string(), FlowBar { date: d(12, 11), buy: 3e6 * 6050.0, sell: 1e6 * 6050.0 })]);
    }

    #[test]
    fn date_column_wins_over_the_file_name() {
        let csv = "date,code,close,foreign buy,foreign sell\n2026-12-01,BBCA,100,10,5\n2026-12-02,BBCA,200,10,5\n";
        let rows = parse("riwayat.csv", csv.as_bytes()).unwrap();
        assert_eq!(rows[1], ("BBCA".to_string(), FlowBar { date: d(12, 2), buy: 2000.0, sell: 1000.0 }));
        assert_eq!(rows[0].1.date, d(12, 1));
    }

    #[test]
    fn missing_columns_and_dates_are_explained() {
        let err = |name: &str, csv: &str| parse(name, csv.as_bytes()).unwrap_err().to_string();
        assert!(err("x-20261211.csv", "Kode Saham,Penutupan,Foreign Buy\nBBCA,1,1\n").contains("Foreign Sell"));
        assert!(err("ringkasan.csv", "Kode Saham,Penutupan,Foreign Buy,Foreign Sell\nBBCA,1,1,1\n").contains("tanggal"));
        assert!(err("x-20261399.csv", "Kode Saham,Penutupan,Foreign Buy,Foreign Sell\nBBCA,1,1,1\n").contains("tanggal"));
        assert!(err("x-20261211.csv", "Kode Saham,Penutupan,Foreign Buy,Foreign Sell\n").contains("tidak berisi"));
        assert!(parse("x-20261211.xlsx", b"bukan xlsx").is_err());
    }

    #[test]
    fn numbers_with_either_thousands_separator() {
        for (text, value) in [("1234", 1234.0), ("1,234,500", 1_234_500.0), ("1.234.500", 1_234_500.0), ("6.050", 6050.0),
            ("1,655.50", 1655.5), ("1.655,50", 1655.5), ("1655.5", 1655.5), (" 7 ", 7.0)] {
            assert_eq!(number(text), Some(value), "{text}");
        }
        assert_eq!(number("-"), None);
        assert_eq!(number(""), None);
    }
}
