//! Uji historis aliran dana asing atas data yang tersimpan.

use std::collections::HashMap;

use chrono::NaiveDate;
use polars::prelude::*;
use scanner_core::foreign::{FOREIGN_NET_COL, ForeignResult, ForeignTest, TURNOVER_COL, chance};
use sqlx::PgPool;

use crate::db::prices::PriceRow;
use crate::db::{foreign as flows, prices};
use crate::error::AppError;
use crate::frame::prices_frame;

/// Jumlah ticker yang dimuat sekaligus, supaya memori tetap kecil.
const BATCH: usize = 100;

/// Banyaknya pembanding acak (arus asing yang digeser waktunya).
const PLACEBOS: usize = 400;

pub struct Trial {
    pub results: Vec<ForeignResult>,
    /// Peluang kebetulan menghasilkan selisih sebesar itu, per aturan dan horizon (0–1).
    pub chance: Vec<Vec<Option<f64>>>,
}

pub async fn run(pool: &PgPool) -> Result<Trial, AppError> {
    let mut frames = Vec::new();
    for batch in flows::tickers(pool).await?.chunks(BATCH) {
        let rows = prices::history_many(pool, batch).await?;
        let net: HashMap<_, _> =
            flows::net_many(pool, batch).await?.into_iter().map(|(ticker, date, net)| ((ticker, date), net)).collect();
        frames.push(tokio::task::spawn_blocking(move || frame(&rows, &net)).await?.map_err(anyhow::Error::from)?);
    }
    tokio::task::spawn_blocking(move || {
        let mut test = ForeignTest::default();
        for df in &frames {
            test.add(df)?;
        }
        let results = test.finish();
        let chance = chance(&frames, &results, PLACEBOS)?;
        Ok(Trial { results, chance })
    })
    .await?
}

fn frame(rows: &[PriceRow], net: &HashMap<(String, NaiveDate), f64>) -> PolarsResult<DataFrame> {
    let mut df = prices_frame(rows)?;
    let flow: Vec<Option<f64>> = rows.iter().map(|r| net.get(&(r.ticker.clone(), r.date)).copied()).collect();
    let turnover: Vec<f64> = rows.iter().map(|r| r.close * r.volume as f64).collect();
    df.with_column(Column::new(FOREIGN_NET_COL.into(), flow))?;
    df.with_column(Column::new(TURNOVER_COL.into(), turnover))?;
    Ok(df)
}
