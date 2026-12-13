//! Zapi (zapi.ink): `finance:idx/stock-history` memberi seluruh riwayat satu saham dalam satu panggilan.

use async_trait::async_trait;
use chrono::NaiveDate;
use serde::Deserialize;

use super::{ForeignSource, get};
use crate::config::Secret;
use crate::db::foreign::FlowBar;
use crate::ingest::FetchError;

const URL: &str = "https://api.zapi.ink/v1/finance:idx/stock-history";

#[derive(Deserialize)]
struct Response {
    data: History,
}

#[derive(Deserialize)]
struct History {
    items: Vec<Item>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    date: NaiveDate,
    foreign_buy_value: Option<f64>,
    foreign_sell_value: Option<f64>,
}

/// Urut dari tanggal terlama; hari tanpa data asing dibuang.
pub fn parse(json: &str) -> Result<Vec<FlowBar>, FetchError> {
    let resp: Response = serde_json::from_str(json).map_err(|e| FetchError::Invalid(e.to_string()))?;
    let mut bars: Vec<FlowBar> = resp
        .data
        .items
        .into_iter()
        .filter_map(|i| Some(FlowBar { date: i.date, buy: i.foreign_buy_value?, sell: i.foreign_sell_value? }))
        .collect();
    bars.sort_by_key(|b| b.date);
    Ok(bars)
}

pub struct Zapi {
    client: reqwest::Client,
    key: Secret,
}

impl Zapi {
    pub fn new(client: reqwest::Client, key: Secret) -> Self {
        Self { client, key }
    }
}

#[async_trait]
impl ForeignSource for Zapi {
    fn name(&self) -> &'static str {
        "zapi"
    }

    /// Satu panggilan 5 Zap, berapa pun panjang rentangnya.
    fn cost(&self, _from: NaiveDate, _to: NaiveDate) -> u32 {
        5
    }

    fn unit(&self) -> &'static str {
        "Zap"
    }

    async fn history(&self, ticker: &str, from: NaiveDate, to: NaiveDate) -> Result<Vec<FlowBar>, FetchError> {
        let (from, to) = (from.to_string(), to.to_string());
        let query = [("code", ticker), ("from", &from), ("to", &to)];
        parse(&get(self.client.get(URL).query(&query), "x-api-key", &self.key).await?)
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;
    use crate::db::foreign::FlowBar;
    use crate::ingest::FetchError;

    #[test]
    fn parses_history_oldest_first() {
        let json = r#"{"project":"finance:idx","data":{"to":"2026-08-07","code":"SSIA","count":3,"unit":"shares","items":[
            {"date":"2026-08-07","close":1670,"volume":8596500,"value":14356282500,"foreignBuyValue":1265192000,
             "foreignSellValue":483632000,"foreignBuyShares":757600,"foreignSellShares":289600,"netForeignValue":781560000},
            {"date":"2026-08-06","close":1655,"foreignBuyValue":1200702500,"foreignSellValue":4997769000},
            {"date":"2026-08-05","close":1670,"foreignBuyValue":null,"foreignSellValue":null}
        ],"valueBasis":"close"},"timestamp":"2026-06-13T02:22:00Z"}"#;
        let d = |day| NaiveDate::from_ymd_opt(2026, 8, day).unwrap();
        assert_eq!(parse(json).unwrap(), [
            FlowBar { date: d(6), buy: 1_200_702_500.0, sell: 4_997_769_000.0 },
            FlowBar { date: d(7), buy: 1_265_192_000.0, sell: 483_632_000.0 },
        ], "hari tanpa data asing dibuang");
    }

    #[test]
    fn unknown_shapes_are_errors() {
        assert!(matches!(parse("bukan json"), Err(FetchError::Invalid(_))));
        assert!(matches!(parse(r#"{"error":"quota exceeded"}"#), Err(FetchError::Invalid(_))));
    }
}
