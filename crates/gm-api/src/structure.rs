//! The multi-timeframe structure read, live (0.30, Experimental): the rules of
//! `gm_domain::analysis::structure` (CHART-TO-QUANT §21) on today's bars, every 5 minutes, for the
//! instruments the intraday job watches plus gold and silver. Two pairs:
//! - **daily→1h:** daily bars (a year) for the trend and zones, hourly bars (built from 5 days of
//!   5-minute bars) for the break;
//! - **1h→5m:** hourly bars (built from the same 5-minute bars) and the 5-minute bars.
//!
//! Each 1h→5m setup is scored once its session has ended (1:2 target, half at 1:1, the trader's
//! way) and written to `structure.jsonl` on the data volume, so a live record grows beside the
//! test (`bin/structure`, `structure.json`).
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use axum::{Json, extract::State};
use chrono::{DateTime, Utc};
use gm_domain::analysis::structure::{
    Candle, Higher, Manage, Side, Trend, follow, resample, setups,
};
use serde_json::{Value, json};

use crate::AppState;

pub(crate) type Shared = Arc<RwLock<Live>>;

#[derive(Default, Clone)]
pub(crate) struct Live {
    pub at: Option<DateTime<Utc>>,
    pub markets: BTreeMap<&'static str, Vec<Value>>,
    /// Setups already written to the record: (symbol, setup start).
    pub recorded: std::collections::HashSet<(String, i64)>,
}

const EVERY: std::time::Duration = std::time::Duration::from_secs(5 * 60);
const METALS: [&str; 2] = ["GC=F", "SI=F"];
const RECORD: &str = "structure.jsonl";

fn cost(market: &str) -> f64 {
    match market {
        "NSE" => gm_domain::asset::EQUITY_INTRADAY.rate,
        "US" => gm_domain::asset::US_EQUITY_INTRADAY.rate,
        _ => gm_domain::asset::CURRENCY_FUTURES.rate,
    }
}

/// The read of one instrument on one pair: trend, nearest zones, the latest setup if any.
fn read(
    pair: &str,
    high: Vec<Candle>,
    low: &[Candle],
    cost: f64,
    now: i64,
) -> Option<(Value, Option<Value>)> {
    let high = Higher::of(high);
    let h = high.closed_by(now)?;
    let trend = high.trend[h];
    let last = *low.last()?;
    let zones: Vec<Value> = high.zones[h]
        .iter()
        .map(|z| json!({"demand": z.demand, "low": z.low, "high": z.high}))
        .collect();
    let found = setups(low, &high);
    let today = |t: i64| t.div_euclid(86_400) == last.t.div_euclid(86_400);
    let setup = found.iter().rev().find(|s| today(low[s.i].t)).copied();
    let mut scored = None;
    let state = match setup {
        Some(s) => {
            let risk = (s.entry - s.stop).abs();
            let dir = if s.side == Side::Long { 1.0 } else { -1.0 };
            let so_far = follow(low, &s, 2.0, Manage::HalfAtOne, low.len() - 1, cost);
            // A session over: the setup is scored (1:2, half at 1:1).
            if pair == "1h→5m" && now >= last.end + 3600 {
                scored = Some(json!({"t": low[s.i].t, "ret": so_far.ret, "r": so_far.r}));
            }
            json!({
                "side": s.side, "entry": s.entry, "stop": s.stop, "minute_t": low[s.i].t,
                "target_2": s.entry + dir * 2.0 * risk, "target_3": s.entry + dir * 3.0 * risk,
                "so_far": so_far.ret, "r_so_far": so_far.r, "stopped": so_far.r <= -0.999,
            })
        }
        None => Value::Null,
    };
    Some((
        json!({
            "pair": pair,
            "trend": match trend { Trend::Up => "up", Trend::Down => "down", Trend::None => "none" },
            "zones": zones, "price": last.close, "setup": state,
        }),
        scored,
    ))
}

async fn scan(state: &AppState) {
    let now = Utc::now().timestamp();
    let mut list = crate::intraday::watched(state);
    list.extend(METALS.iter().map(|m| ("Metals", m.to_string(), None)));
    let mut markets: BTreeMap<&'static str, Vec<Value>> = BTreeMap::new();
    let mut finished: Vec<(String, i64, Value)> = Vec::new();
    for (market, sym, name) in list {
        let Ok(five) = state.yahoo.intraday(&sym, "5d").await else {
            continue;
        };
        let five: Vec<Candle> = five
            .points
            .iter()
            .filter(|p| p.close > 0.0 && p.t + 300 <= now)
            .map(|p| Candle {
                t: p.t,
                end: p.t + 300,
                open: p.open,
                high: p.high,
                low: p.low,
                close: p.close,
            })
            .collect();
        if five.len() < 50 {
            continue;
        }
        let hourly = resample(&five, |t| t.div_euclid(3600));
        let mut reads = Vec::new();
        if let Ok(d) = state.yahoo.chart(&sym, "1y").await {
            let daily: Vec<Candle> = d
                .bars
                .iter()
                .filter_map(|b| {
                    let t = b.date.and_hms_opt(0, 0, 0)?.and_utc().timestamp();
                    Some(Candle {
                        t,
                        end: t + 86_400,
                        open: b.open,
                        high: b.high,
                        low: b.low,
                        close: b.close,
                    })
                })
                .collect();
            if let Some((r, _)) = read("daily→1h", daily, &hourly, cost(market), now)
                && !lost(market, "daily→1h")
            {
                reads.push(r);
            }
        }
        if let Some((r, scored)) = read("1h→5m", hourly.clone(), &five, cost(market), now) {
            if let Some(s) = scored {
                finished.push((
                    sym.clone(),
                    s["t"].as_i64().unwrap_or(0),
                    json!({"market": market, "symbol": sym, "score": s}),
                ));
            }
            // Scored either way; not shown where every tested variant lost reliably (0.32).
            if !lost(market, "1h→5m") {
                reads.push(r);
            }
        }
        markets
            .entry(market)
            .or_default()
            .push(json!({"symbol": sym, "name": name, "reads": reads}));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
    let mut live = state.structure.write().expect("structure lock");
    if let Some(dir) = &state.data_dir {
        let mut lines = String::new();
        for (sym, t, row) in &finished {
            if live.recorded.insert((sym.clone(), *t)) {
                lines += &format!("{row}\n");
            }
        }
        if !lines.is_empty() {
            use std::io::Write as _;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join(RECORD))
            {
                let _ = f.write_all(lines.as_bytes());
            }
        }
    }
    live.at = Some(Utc::now());
    live.markets = markets;
}

pub(crate) fn spawn(state: AppState) {
    if let Some(dir) = &state.data_dir
        && let Ok(text) = std::fs::read_to_string(dir.join(RECORD))
    {
        let mut live = state.structure.write().expect("structure lock");
        for v in text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        {
            if let (Some(s), Some(t)) = (v["symbol"].as_str(), v["score"]["t"].as_i64()) {
                live.recorded.insert((s.to_string(), t));
            }
        }
    }
    tokio::spawn(async move {
        loop {
            scan(&state).await;
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// The live record by market: setups scored, average after costs, share that made money.
/// Whether every tested variant of this market and pair lost money reliably (t ≤ −2 over
/// months, `structure.json`): e.g. NSE and currencies on 1h→5m.
pub(crate) fn lost(market: &str, pair: &str) -> bool {
    static STUDY: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    let study = STUDY
        .get_or_init(|| serde_json::from_str(include_str!("structure.json")).unwrap_or_default());
    let ts: Vec<f64> = study["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["market"] == market && r["pair"] == pair)
        .filter_map(|r| r["t"].as_f64())
        .collect();
    !ts.is_empty() && ts.iter().all(|t| *t <= -2.0)
}

pub(crate) fn record(state: &AppState) -> Vec<Value> {
    let Some(dir) = &state.data_dir else {
        return Vec::new();
    };
    let text = std::fs::read_to_string(dir.join(RECORD)).unwrap_or_default();
    let mut by: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for v in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        if let (Some(m), Some(x)) = (v["market"].as_str(), v["score"]["ret"].as_f64()) {
            by.entry(m.to_string()).or_default().push(x);
        }
    }
    by.into_iter()
        .map(|(market, v)| {
            let n = v.len() as f64;
            json!({"market": market, "setups": v.len(), "mean": v.iter().sum::<f64>() / n,
                "win": v.iter().filter(|x| **x > 0.0).count() as f64 / n})
        })
        .collect()
}

/// `GET /api/v1/structure`: today's structure read per instrument, the live record, the test.
pub(crate) async fn route(State(state): State<AppState>) -> Json<Value> {
    let live = state.structure.read().expect("structure lock").clone();
    Json(json!({
        "at": live.at,
        "markets": live.markets,
        "record": record(&state),
        "study": serde_json::from_str::<Value>(include_str!("structure.json")).unwrap_or_default(),
    }))
}

#[cfg(test)]
mod lost_tests {
    #[test]
    fn pairs_whose_every_variant_lost_are_not_shown_live() {
        assert!(super::lost("FX", "1h→5m"));
        assert!(super::lost("NSE", "1h→5m"));
        assert!(!super::lost("US", "4h→15m"));
        assert!(!super::lost("Metals", "daily→1h"));
    }
}
