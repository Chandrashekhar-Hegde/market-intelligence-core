//! Upstox's live market-data feed (v3): real trades for NSE shares, the ones Yahoo's stream
//! skips included (FAILURES 10b).
//!
//! - `GET /v3/feed/market-data-feed/authorize` gives a one-time `wss://` address.
//! - A binary JSON frame subscribes: `{"guid","method":"sub","data":{"mode":"ltpc",
//!   "instrumentKeys":[…]}}`.
//! - Every reply is a protobuf `FeedResponse` (`MarketDataFeedV3.proto`): a map from
//!   instrument key to its last traded price, time (ms), quantity and previous close.
//!
//! Docs: https://upstox.com/developer/api-documentation/v3/get-market-data-feed

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
use tokio_tungstenite::tungstenite::Message;

use crate::{ProviderError, yahoo_stream::Tick};

pub const SOURCE: &str = "Upstox live feed";

#[derive(Clone, PartialEq, prost::Message)]
struct FeedResponse {
    #[prost(map = "string, message", tag = "2")]
    feeds: HashMap<String, Feed>,
}

/// `Feed`'s `oneof` holds `ltpc` at tag 1; the other members (full depth, greeks) are left out.
#[derive(Clone, PartialEq, prost::Message)]
struct Feed {
    #[prost(message, optional, tag = "1")]
    ltpc: Option<Ltpc>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Ltpc {
    #[prost(double, tag = "1")]
    ltp: f64,
    #[prost(int64, tag = "2")]
    ltt: i64,
    #[prost(int64, tag = "3")]
    ltq: i64,
    #[prost(double, tag = "4")]
    cp: f64,
}

/// One frame's trades as ticks, named by `names` (instrument key → symbol); keys not asked
/// for, and prices that are not prices, are dropped.
pub fn decode(frame: &[u8], names: &HashMap<String, String>) -> Result<Vec<Tick>, ProviderError> {
    let r = FeedResponse::decode(frame)
        .map_err(|e| ProviderError::Unavailable(format!("upstox feed frame: {e}")))?;
    Ok(r.feeds
        .into_iter()
        .filter_map(|(key, f)| {
            let l = f.ltpc?;
            let symbol = names.get(&key)?.clone();
            let tick_time = DateTime::<Utc>::from_timestamp_millis(l.ltt)?;
            (l.ltp.is_finite() && l.ltp > 0.0).then(|| {
                let change = if l.cp > 0.0 { l.ltp - l.cp } else { 0.0 };
                Tick {
                    symbol,
                    price: l.ltp,
                    change,
                    change_pct: if l.cp > 0.0 {
                        change / l.cp * 100.0
                    } else {
                        0.0
                    },
                    day_high: None,
                    day_low: None,
                    day_volume: None,
                    currency: Some("INR".into()),
                    exchange: Some("NSE".into()),
                    tick_time,
                    source: SOURCE.to_string(),
                }
            })
        })
        .collect())
}

/// The subscription frame for `keys` in `ltpc` mode.
pub fn subscribe_frame(keys: &[&String]) -> Vec<u8> {
    serde_json::json!({
        "guid": "gm-flow",
        "method": "sub",
        "data": {"mode": "ltpc", "instrumentKeys": keys},
    })
    .to_string()
    .into_bytes()
}

/// One session: authorize, connect, subscribe to `names`' keys, and hand every tick to `on`
/// until the socket closes or goes quiet for `silent`.
pub async fn session(
    base: &str,
    token: &str,
    names: &HashMap<String, String>,
    silent: std::time::Duration,
    mut on: impl FnMut(Tick),
) -> Result<(), ProviderError> {
    let bad = |e: String| ProviderError::Unavailable(format!("upstox feed: {e}"));
    let auth: serde_json::Value = reqwest::Client::new()
        .get(format!("{base}/v3/feed/market-data-feed/authorize"))
        .bearer_auth(token)
        .header("accept", "application/json")
        .send()
        .await
        .map_err(|e| bad(e.to_string()))?
        .json()
        .await
        .map_err(|e| bad(e.to_string()))?;
    let url = auth["data"]["authorized_redirect_uri"]
        .as_str()
        .ok_or_else(|| bad(format!("authorize: {}", auth["errors"])))?;
    let (mut ws, _) = tokio_tungstenite::connect_async(url)
        .await
        .map_err(|e| bad(e.to_string()))?;
    let keys: Vec<&String> = names.keys().collect();
    ws.send(Message::Binary(subscribe_frame(&keys).into()))
        .await
        .map_err(|e| bad(e.to_string()))?;
    loop {
        let next = tokio::time::timeout(silent, ws.next())
            .await
            .map_err(|_| bad("quiet".into()))?;
        match next {
            Some(Ok(Message::Binary(b))) => decode(&b, names)?.into_iter().for_each(&mut on),
            Some(Ok(Message::Ping(p))) => {
                let _ = ws.send(Message::Pong(p)).await;
            }
            Some(Ok(Message::Close(_))) | None => return Ok(()),
            Some(Ok(_)) => {}
            Some(Err(e)) => return Err(bad(e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(key: &str, ltp: f64, ltt: i64, cp: f64) -> Vec<u8> {
        FeedResponse {
            feeds: HashMap::from([(
                key.to_string(),
                Feed {
                    ltpc: Some(Ltpc {
                        ltp,
                        ltt,
                        ltq: 5,
                        cp,
                    }),
                },
            )]),
        }
        .encode_to_vec()
    }

    #[test]
    fn a_frame_reads_as_named_ticks_and_drops_keys_not_asked_for() {
        let names = HashMap::from([("NSE_EQ|INE002A01018".to_string(), "RELIANCE.NS".to_string())]);
        let t = decode(
            &frame("NSE_EQ|INE002A01018", 1300.0, 1_798_009_265_000, 1250.0),
            &names,
        )
        .unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].symbol, "RELIANCE.NS");
        assert_eq!(t[0].price, 1300.0);
        assert!((t[0].change_pct - 4.0).abs() < 1e-9);
        assert_eq!(t[0].tick_time.timestamp(), 1_798_009_265);
        assert!(
            decode(&frame("NSE_EQ|OTHER", 10.0, 1, 9.0), &names)
                .unwrap()
                .is_empty()
        );
        assert!(
            decode(&frame("NSE_EQ|INE002A01018", 0.0, 1, 9.0), &names)
                .unwrap()
                .is_empty()
        );
    }

    /// Live: a real session delivers a RELIANCE trade (needs GM_UPSTOX_TOKEN, NSE hours).
    #[tokio::test]
    #[ignore]
    async fn live_upstox_feed_delivers_a_trade() {
        crate::yahoo_stream::install_crypto_provider();
        let token = std::env::var("GM_UPSTOX_TOKEN").expect("GM_UPSTOX_TOKEN");
        let names = HashMap::from([("NSE_EQ|INE002A01018".to_string(), "RELIANCE.NS".to_string())]);
        let mut got = Vec::new();
        let r = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            session(
                crate::upstox::BASE,
                token.trim(),
                &names,
                std::time::Duration::from_secs(15),
                |t| got.push(t),
            ),
        )
        .await;
        println!("{r:?} {:?}", got.first());
        assert!(!got.is_empty(), "no trade in 20 s");
    }
}
