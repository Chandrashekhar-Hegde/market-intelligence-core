use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PriceBar {
    pub symbol: String,
    pub date: NaiveDate,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub adj_close: Option<f64>,
    pub volume: i64,
    pub source: String,
}

impl PriceBar {
    /// Close adjusted for splits and dividends, so returns across ex-dates are total returns.
    /// Falls back to `close` when the source supplies no adjustment.
    pub fn adjusted_close(&self) -> f64 {
        self.adj_close.unwrap_or(self.close)
    }
}
