//! Sectors (sectors.app): `/v2/foreign-flow/{kode}/`, paling lama 90 hari per panggilan.

use std::time::Duration;

use async_trait::async_trait;
use chrono::{Days, NaiveDate};
use serde::Deserialize;

use super::{ForeignSource, get};
use crate::config::Secret;
use crate::db::foreign::FlowBar;
use crate::ingest::FetchError;

const URL: &str = "https://api.sectors.app/v2/foreign-flow";
const MAX_DAYS: u64 = 90;
const GAP: Duration = Duration::from_millis(500);

#[derive(Deserialize)]
struct Response {
    data: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    date: NaiveDate,
    foreign_buy_idr: Option<f64>,
    foreign_sell_idr: Option<f64>,
}

pub fn parse(json: &str) -> Result<Vec<FlowBar>, FetchError> {
    let resp: Response = serde_json::from_str(json).map_err(|e| FetchError::Invalid(e.to_string()))?;
    Ok(resp
        .data
        .into_iter()
        .filter_map(|i| Some(FlowBar { date: i.date, buy: i.foreign_buy_idr?, sell: i.foreign_sell_idr? }))
        .collect())
}

/// Memecah rentang menjadi potongan paling panjang `MAX_DAYS` hari, kedua ujungnya ikut.
fn windows(from: NaiveDate, to: NaiveDate) -> Vec<(NaiveDate, NaiveDate)> {
    let mut out = Vec::new();
    let mut start = from;
    while start <= to {
        out.push((start, (start + Days::new(MAX_DAYS - 1)).min(to)));
        start = start + Days::new(MAX_DAYS);
    }
    out
}

pub struct Sectors {
    client: reqwest::Client,
    key: Secret,
}

impl Sectors {
    pub fn new(client: reqwest::Client, key: Secret) -> Self {
        Self { client, key }
    }
}

#[async_trait]
impl ForeignSource for Sectors {
    fn name(&self) -> &'static str {
        "sectors"
    }

    fn cost(&self, from: NaiveDate, to: NaiveDate) -> u32 {
        windows(from, to).len() as u32
    }

    fn unit(&self) -> &'static str {
        "kredit"
    }

    async fn history(&self, ticker: &str, from: NaiveDate, to: NaiveDate) -> Result<Vec<FlowBar>, FetchError> {
        let mut out = Vec::new();
        for (i, (start, end)) in windows(from, to).into_iter().enumerate() {
            if i > 0 {
                tokio::time::sleep(GAP).await;
            }
            let query = [("start", start.to_string()), ("end", end.to_string())];
            let request = self.client.get(format!("{URL}/{ticker}/")).query(&query);
            out.extend(parse(&get(request, "Authorization", &self.key).await?)?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;
    use crate::db::foreign::FlowBar;
    use crate::ingest::FetchError;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn parses_rupiah_values() {
        let json = r#"{"symbol":"BBCA.JK","start":"2025-05-01","end":"2025-05-05","data":[
            {"date":"2025-05-02","net_foreign_inflow":146476750000,"foreign_buy_idr":558094712500,
             "foreign_sell_idr":411617962500,"foreign_share":0.5875},
            {"date":"2025-05-05","net_foreign_inflow":null,"foreign_buy_idr":null,"foreign_sell_idr":null,"foreign_share":null}]}"#;
        assert_eq!(parse(json).unwrap(), [FlowBar { date: d(2025, 5, 2), buy: 558_094_712_500.0, sell: 411_617_962_500.0 }]);
        assert!(matches!(parse(r#"{"error":"BAD_REQUEST"}"#), Err(FetchError::Invalid(_))));
    }

    #[test]
    fn long_ranges_are_split_into_90_day_windows() {
        let w = windows(d(2025, 1, 1), d(2025, 7, 1));
        assert_eq!(w, [(d(2025, 1, 1), d(2025, 3, 31)), (d(2025, 4, 1), d(2025, 6, 29)), (d(2025, 6, 30), d(2025, 7, 1))]);
        assert!(w.iter().all(|(a, b)| (*b - *a).num_days() < 90));
        assert_eq!(windows(d(2025, 1, 1), d(2025, 1, 1)), [(d(2025, 1, 1), d(2025, 1, 1))]);
        assert!(windows(d(2025, 1, 2), d(2025, 1, 1)).is_empty());
    }
}
