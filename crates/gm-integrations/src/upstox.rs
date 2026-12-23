//! Upstox's market data (0.31), with the owner's read-only Analytics Token (`GM_UPSTOX_TOKEN`,
//! a year long, kept in Railway only). Used for NSE's 1-minute bars: Upstox serves them back to
//! January 2022 (checked on 13 Dec 2026), where Yahoo keeps 7 days.
//! - History: `GET /v3/historical-candle/{key}/minutes/{n}/{to}/{from}`, at most one month a call
//!   for 1-minute bars ("Invalid date range" otherwise), newest candle first.
//! - Keys: Upstox's public instrument file maps a symbol to `NSE_EQ|<ISIN>`.
//!
//! Docs: https://upstox.com/developer/api-documentation/v3/get-historical-candle-data
use std::collections::HashMap;

use chrono::NaiveDate;
use serde::Deserialize;

use crate::ProviderError;

pub const BASE: &str = "https://api.upstox.com";
/// Upstox's daily instrument file for NSE (public, gzip JSON).
pub const INSTRUMENTS: &str =
    "https://assets.upstox.com/market-quote/instruments/exchange/NSE.json.gz";
/// NSE's continuous session ends at 15:30 IST; later bars are the closing session, traded only at
/// the closing price.
const CLOSE_MINUTE: u32 = 15 * 60 + 30;

/// One minute: its start (Unix seconds) and prices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Minute {
    pub t: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

#[derive(Deserialize)]
struct Reply {
    status: String,
    data: Option<Data>,
    #[serde(default)]
    errors: Vec<Problem>,
}

#[derive(Deserialize)]
struct Data {
    candles: Vec<(String, f64, f64, f64, f64, f64, f64)>,
}

#[derive(Deserialize)]
struct Problem {
    message: Option<String>,
}

/// Candles oldest first, continuous session only. An error reply, or a reply without candles,
/// is an error carrying what Upstox said (never read as "no trading").
pub fn parse_candles(body: &str) -> Result<Vec<Minute>, ProviderError> {
    let r: Reply = serde_json::from_str(body).map_err(|e| {
        ProviderError::Unavailable(format!(
            "upstox: {e}: {}",
            body.chars().take(200).collect::<String>()
        ))
    })?;
    let Some(data) = r.data.filter(|_| r.status == "success") else {
        let why: Vec<String> = r.errors.into_iter().filter_map(|p| p.message).collect();
        return Err(ProviderError::Unavailable(format!(
            "upstox: {}",
            why.join("; ")
        )));
    };
    let mut out: Vec<Minute> = data
        .candles
        .into_iter()
        .filter_map(|(t, open, high, low, close, volume, _)| {
            let at = chrono::DateTime::parse_from_rfc3339(&t).ok()?;
            use chrono::Timelike;
            let m = at.hour() * 60 + at.minute();
            (m < CLOSE_MINUTE).then_some(Minute {
                t: at.timestamp(),
                open,
                high,
                low,
                close,
                volume,
            })
        })
        .collect();
    out.reverse();
    Ok(out)
}

/// NSE shares (segment NSE_EQ, type EQ) by trading symbol → instrument key.
pub fn instrument_keys(json: &str) -> Result<HashMap<String, String>, ProviderError> {
    #[derive(Deserialize)]
    struct Row {
        segment: String,
        instrument_type: String,
        trading_symbol: String,
        instrument_key: String,
    }
    let rows: Vec<Row> = serde_json::from_str(json)
        .map_err(|e| ProviderError::Unavailable(format!("upstox instruments: {e}")))?;
    Ok(rows
        .into_iter()
        .filter(|r| r.segment == "NSE_EQ" && r.instrument_type == "EQ")
        .map(|r| (r.trading_symbol, r.instrument_key))
        .collect())
}

/// The instrument file as served (gzip): its header skipped, the deflate stream inflated.
pub fn instrument_keys_gz(gz: &[u8]) -> Result<HashMap<String, String>, ProviderError> {
    let bad = |why: &str| ProviderError::Unavailable(format!("upstox instruments: {why}"));
    if gz.len() < 18 || gz[..3] != [0x1f, 0x8b, 8] {
        return Err(bad("not gzip"));
    }
    let flags = gz[3];
    let mut at = 10;
    if flags & 4 != 0 {
        at += 2 + u16::from_le_bytes([gz[10], gz[11]]) as usize;
    }
    for bit in [8, 16] {
        if flags & bit != 0 {
            at += gz[at.min(gz.len())..]
                .iter()
                .position(|b| *b == 0)
                .ok_or_else(|| bad("header"))?
                + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    let raw = miniz_oxide::inflate::decompress_to_vec(gz.get(at..).ok_or_else(|| bad("header"))?)
        .map_err(|e| bad(&format!("inflate: {e:?}")))?;
    instrument_keys(&String::from_utf8_lossy(&raw))
}

pub struct Upstox {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl Upstox {
    /// From `GM_UPSTOX_TOKEN`; None without it.
    pub fn from_env() -> Option<Self> {
        let token = std::env::var("GM_UPSTOX_TOKEN")
            .ok()
            .filter(|t| !t.trim().is_empty())?;
        Some(Self::new(BASE, token.trim()))
    }

    pub fn new(base: &str, token: &str) -> Self {
        Self {
            http: reqwest::Client::new(),
            base: base.trim_end_matches('/').to_string(),
            token: token.to_string(),
        }
    }

    /// `n`-minute candles from `from` to `to` (inclusive, at most a month for 1-minute bars).
    pub async fn minutes(
        &self,
        key: &str,
        n: u32,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<Minute>, ProviderError> {
        let url = format!(
            "{}/v3/historical-candle/{}/minutes/{n}/{to}/{from}",
            self.base,
            key.replace('|', "%7C")
        );
        self.candles(&url).await
    }

    async fn candles(&self, url: &str) -> Result<Vec<Minute>, ProviderError> {
        let body = self
            .http
            .get(url)
            .bearer_auth(&self.token)
            .header("accept", "application/json")
            .send()
            .await
            .map_err(|e| ProviderError::Unavailable(format!("upstox: {e}")))?
            .text()
            .await
            .map_err(|e| ProviderError::Unavailable(format!("upstox: {e}")))?;
        parse_candles(&body)
    }

    /// Today's `n`-minute candles so far (`GET /v3/historical-candle/intraday/{key}/minutes/{n}`,
    /// same answer shape as history).
    pub async fn today(&self, key: &str, n: u32) -> Result<Vec<Minute>, ProviderError> {
        let url = format!(
            "{}/v3/historical-candle/intraday/{}/minutes/{n}",
            self.base,
            key.replace('|', "%7C")
        );
        self.candles(&url).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candles_come_oldest_first_without_the_closing_session() {
        let m = parse_candles(include_str!("../tests/fixtures/upstox_candles.json")).unwrap();
        // Five recorded: 09:15-09:17 and two closing-session minutes (15:38, 15:39), dropped.
        assert_eq!(m.len(), 3);
        assert!(m.windows(2).all(|w| w[0].t + 60 == w[1].t));
        let first = m[0];
        assert_eq!(
            (first.open, first.high, first.low, first.close, first.volume),
            (1274.0, 1275.7, 1269.0, 1273.4, 513_299.0)
        );
        // 09:15 IST on 11 Dec 2026.
        assert_eq!(first.t, 1_796_960_700);
    }

    #[test]
    fn an_error_reply_is_an_error_with_upstoxs_words() {
        let e = parse_candles(include_str!("../tests/fixtures/upstox_error.json")).unwrap_err();
        assert!(e.to_string().contains("Invalid date range"), "{e}");
        assert!(parse_candles("<html>").is_err());
    }

    #[test]
    fn keys_cover_nse_shares_only() {
        let k = instrument_keys(include_str!("../tests/fixtures/upstox_instruments.json")).unwrap();
        assert_eq!(k.len(), 2);
        assert_eq!(k["RELIANCE"], "NSE_EQ|INE002A01018");
        assert_eq!(k["TCS"], "NSE_EQ|INE467B01029");
        // The same file gzipped, with its name in the header, as Upstox serves it.
        let gz = instrument_keys_gz(include_bytes!(
            "../tests/fixtures/upstox_instruments.json.gz"
        ));
        assert_eq!(gz.unwrap(), k);
        assert!(instrument_keys_gz(b"not gzip at all, really").is_err());
    }
}
