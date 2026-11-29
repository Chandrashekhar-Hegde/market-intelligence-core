//! OpenFIGI, Bloomberg's open symbology service: a free, documented search over listings
//! (https://www.openfigi.com/api). Used only when Yahoo's search answers with nothing, which it
//! sometimes does to cloud servers. Without an API key it allows a few searches a minute, which
//! is plenty for a backup.
//!
//! Not used: Google Finance (no API; its terms don't allow scraping) and Bloomberg's paid feeds.
use serde::Deserialize;

use crate::{ProviderError, markets, yahoo::SearchHit};

pub const BASE: &str = "https://api.openfigi.com";
/// Results kept from one search.
const MAX_HITS: usize = 25;

/// Bloomberg exchange codes the app can chart, with Yahoo's suffix for each ("" for the US).
const EXCHANGES: &[(&str, &str)] = &[
    ("IS", "NS"),
    ("IB", "BO"),
    ("US", ""),
    ("LN", "L"),
    ("GY", "DE"),
    ("FP", "PA"),
    ("NA", "AS"),
    ("BB", "BR"),
    ("IM", "MI"),
    ("SM", "MC"),
    ("SW", "SW"),
    ("SS", "ST"),
    ("DC", "CO"),
    ("NO", "OL"),
    ("JT", "T"),
    ("HK", "HK"),
    ("CG", "SS"),
    ("CS", "SZ"),
    ("KS", "KS"),
    ("TT", "TW"),
    ("AT", "AX"),
    ("NZ", "NZ"),
    ("CT", "TO"),
    ("BZ", "SA"),
];

#[derive(Deserialize)]
struct Reply {
    #[serde(default)]
    data: Vec<Listing>,
    error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listing {
    ticker: Option<String>,
    name: Option<String>,
    exch_code: Option<String>,
    security_type: Option<String>,
}

/// Yahoo's spelling of a Bloomberg ticker on an exchange: `BRK/B` is `BRK-B`, Hong Kong pads
/// to four digits (`700` is `0700.HK`).
fn yahoo_symbol(ticker: &str, suffix: &str) -> String {
    let t = ticker.replace('/', "-");
    let t = if suffix == "HK" && t.len() < 4 && t.bytes().all(|b| b.is_ascii_digit()) {
        format!("{t:0>4}")
    } else {
        t
    };
    if suffix.is_empty() {
        t
    } else {
        format!("{t}.{suffix}")
    }
}

/// Shares and exchange-traded funds on exchanges the app knows, as search hits.
pub fn parse(body: &str) -> Result<Vec<SearchHit>, ProviderError> {
    let reply: Reply = serde_json::from_str(body).map_err(|_| {
        // A refusal (rate limit, outage) comes as plain text: say what it was.
        ProviderError::Unavailable(format!(
            "openfigi: {}",
            body.chars().take(200).collect::<String>()
        ))
    })?;
    if let Some(e) = reply.error {
        return Err(ProviderError::Unavailable(format!("openfigi: {e}")));
    }
    let mut hits: Vec<SearchHit> = Vec::new();
    for l in reply.data {
        let (Some(ticker), Some(code), Some(kind)) = (l.ticker, l.exch_code, l.security_type)
        else {
            continue;
        };
        let quote_type = match kind.as_str() {
            "Common Stock" | "REIT" | "ADR" | "Depositary Receipt" => "EQUITY",
            "ETP" => "ETF",
            _ => continue,
        };
        let Some((_, suffix)) = EXCHANGES.iter().find(|(c, _)| *c == code) else {
            continue;
        };
        let symbol = yahoo_symbol(&ticker, suffix);
        if hits.iter().any(|h| h.symbol == symbol) {
            continue;
        }
        let (exchange, country) = markets::listing_market(&symbol, None);
        hits.push(SearchHit {
            name: l.name.unwrap_or_else(|| symbol.clone()),
            symbol,
            exchange: exchange.to_string(),
            country: country.to_string(),
            quote_type: quote_type.to_string(),
        });
        if hits.len() == MAX_HITS {
            break;
        }
    }
    Ok(hits)
}

/// OpenFIGI at a base URL (normally [`BASE`]; tests point it at a stub).
#[derive(Clone)]
pub struct OpenFigiClient {
    http: reqwest::Client,
    base: String,
}

impl OpenFigiClient {
    pub fn new(base: impl Into<String>) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                .build()
                .expect("http client"),
            base: base.into(),
        }
    }

    /// Searches equities by name or ticker.
    pub async fn search(&self, query: &str) -> Result<Vec<SearchHit>, ProviderError> {
        search(&self.http, &self.base, query).await
    }
}

async fn search(
    http: &reqwest::Client,
    base: &str,
    query: &str,
) -> Result<Vec<SearchHit>, ProviderError> {
    let resp = http
        .post(format!("{base}/v3/search"))
        .json(&serde_json::json!({ "query": query, "marketSecDes": "Equity" }))
        .send()
        .await
        .map_err(|e| ProviderError::Unavailable(format!("openfigi: {e}")))?;
    let body = resp
        .text()
        .await
        .map_err(|e| ProviderError::Unavailable(format!("openfigi: {e}")))?;
    parse(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shaped like a real reply (29 Nov 2026, query "reliance industries", Equity).
    const REPLY: &str = r#"{"data":[
        {"figi":"BBG000CDS9H9","name":"RELIANCE INDUSTRIES LIMITED","ticker":"RELIANCE","exchCode":"IS","securityType":"Common Stock","marketSector":"Equity"},
        {"figi":"BBG000CDS9F2","name":"RELIANCE INDUSTRIES LIMITED","ticker":"RELIANCE","exchCode":"IB","securityType":"Common Stock","marketSector":"Equity"},
        {"figi":"x","name":"Reliance Industry","ticker":"RIL=3","exchCode":"IB","securityType":"SINGLE STOCK FUTURE","marketSector":"Equity"},
        {"figi":"y","name":"RELIANCE INDUSTRIES LIMITED","ticker":"RELIANCE","exchCode":"IN","securityType":"Common Stock","marketSector":"Equity"},
        {"figi":"z","name":"BERKSHIRE HATHAWAY INC-CL B","ticker":"BRK/B","exchCode":"US","securityType":"Common Stock","marketSector":"Equity"},
        {"figi":"w","name":"TENCENT HOLDINGS LTD","ticker":"700","exchCode":"HK","securityType":"Common Stock","marketSector":"Equity"},
        {"figi":"v","name":"NIPPON INDIA ETF GOLD BEES","ticker":"GOLDBEES","exchCode":"IS","securityType":"ETP","marketSector":"Equity"}
    ],"next":"abc"}"#;

    #[test]
    fn listings_become_yahoo_symbols_on_known_exchanges() {
        let hits = parse(REPLY).unwrap();
        let symbols: Vec<&str> = hits.iter().map(|h| h.symbol.as_str()).collect();
        // Futures and the composite "IN" listing are dropped.
        assert_eq!(
            symbols,
            [
                "RELIANCE.NS",
                "RELIANCE.BO",
                "BRK-B",
                "0700.HK",
                "GOLDBEES.NS"
            ]
        );
        assert_eq!(hits[0].country, "India");
        assert_eq!(hits[0].exchange, "NSE");
        assert_eq!(hits[1].exchange, "BSE");
        assert_eq!(hits[4].quote_type, "ETF");
    }

    /// Real OpenFIGI (run with `cargo test -p gm-integrations -- --ignored live`).
    #[tokio::test]
    #[ignore = "live network"]
    async fn live_openfigi_finds_reliance_on_nse() {
        let hits = OpenFigiClient::new(BASE)
            .search("reliance industries")
            .await
            .unwrap();
        assert!(
            hits.iter().any(|h| h.symbol == "RELIANCE.NS"),
            "{:?}",
            hits.iter().map(|h| &h.symbol).collect::<Vec<_>>()
        );
    }

    #[test]
    fn refusals_are_errors_that_say_why() {
        let e = parse("Too Many Requests").unwrap_err().to_string();
        assert!(e.contains("Too Many Requests"), "{e}");
        let e = parse(r#"{"error":"Invalid query."}"#)
            .unwrap_err()
            .to_string();
        assert!(e.contains("Invalid query"), "{e}");
        assert!(parse(r#"{"data":[]}"#).unwrap().is_empty());
    }
}
