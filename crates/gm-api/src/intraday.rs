//! Live intraday signals (0.29, Experimental): the rules of `gm_domain::analysis::intraday` on
//! today's 5-minute bars for the most traded NSE and US shares and the currency pairs, every 5
//! minutes while each market trades. Each finished trade is recorded on the data volume, so the
//! live record grows beside the 60-session test (`bin/intraday`, `intraday.json`).
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use axum::{Json, extract::State};
use chrono::{DateTime, Utc};
use gm_domain::analysis::intraday::{Bar, Trade, opening_range, vwap_pullback};
use serde_json::{Value, json};

use crate::AppState;

pub(crate) type Shared = Arc<RwLock<Live>>;

#[derive(Default, Clone)]
pub(crate) struct Live {
    pub at: Option<DateTime<Utc>>,
    pub markets: BTreeMap<&'static str, Vec<Value>>,
    /// The sessions (market, date) already written to the record.
    pub recorded: std::collections::HashSet<(&'static str, String)>,
}

const EVERY: std::time::Duration = std::time::Duration::from_secs(5 * 60);
/// Shares watched per market: the most traded, so a stop or exit can be filled.
const TOP: usize = 30;
const PAIRS: [&str; 7] = [
    "USDINR=X", "EURINR=X", "GBPINR=X", "JPYINR=X", "EURUSD=X", "GBPUSD=X", "JPY=X",
];
const RECORD: &str = "intraday.jsonl";
/// Out this many minutes before the session ends (NSE squares off intraday trades at 15:15–15:20).
const EXIT_BEFORE: i64 = 15;

/// The rules, as tested: name and how it finds today's trade.
type RuleFn = fn(&[Bar], u32) -> Option<Trade>;
const RULES: [(&str, RuleFn); 3] = [
    ("Opening range, 15 minutes", |d, e| opening_range(d, 15, e)),
    ("Opening range, 30 minutes", |d, e| opening_range(d, 30, e)),
    ("VWAP pullback from 90 minutes", |d, e| {
        vwap_pullback(d, 90, e)
    }),
];

/// The SEBI figures the screen opens with (both studies' pages checked on 11 Dec 2026).
pub const SEBI: &str = "Most people lose at this. SEBI found that 71% of individual intraday traders in India's equity cash market lost money in 2022-23 (80% of those trading more than 500 times a year), and that 93% of individual F&O traders lost money over 2021-24, ₹1.81 lakh crore in all. These signals are rules with their record, not a way to make 10% in an hour.";

/// A round trip's costs: NSE intraday and NSE currency futures from `asset`; the US 0.02%
/// (commission-free brokers, SEC and FINRA fees, a cent's spread on liquid shares).
fn cost(market: &str) -> f64 {
    match market {
        "NSE" => gm_domain::asset::EQUITY_INTRADAY.rate,
        "FX" => gm_domain::asset::CURRENCY_FUTURES.rate,
        _ => 0.0002,
    }
}

/// (symbol, name) to watch in each market.
pub(crate) fn watched(state: &AppState) -> Vec<(&'static str, String, Option<String>)> {
    let mut out = Vec::new();
    {
        let guard = state.exchange.read().expect("exchange lock");
        let (store, screened) = &*guard;
        let mut s: Vec<_> = screened.iter().filter(|s| !s.etf).collect();
        s.sort_by(|a, b| b.median_value.total_cmp(&a.median_value));
        out.extend(s.iter().take(TOP).map(|s| {
            (
                "NSE",
                format!("{}.NS", s.symbol),
                store.names.get(&s.symbol).cloned(),
            )
        }));
    }
    if let Some(b) = state.markets.read().expect("markets lock").get("us") {
        let mut s: Vec<_> = b.items.iter().collect();
        s.sort_by(|a, b| b.median_value.total_cmp(&a.median_value));
        out.extend(
            s.iter()
                .take(TOP)
                .map(|s| ("US", s.symbol.clone(), b.names.get(&s.symbol).cloned())),
        );
    }
    out.extend(PAIRS.iter().map(|p| ("FX", p.to_string(), None)));
    out
}

/// Today's closed 5-minute bars in the session, the session's length in minutes, and whether it
/// has ended. Currencies use NSE's currency-segment hours, 09:00–17:00 IST.
fn today(
    market: &str,
    d: &gm_integrations::yahoo::IntradayData,
    now: DateTime<Utc>,
) -> Option<(Vec<Bar>, i64, bool, String)> {
    let (start, end) = if market == "FX" {
        let ist = chrono::FixedOffset::east_opt(19_800)?;
        let day = now.with_timezone(&ist).date_naive();
        let at = |h: u32| {
            day.and_hms_opt(h, 0, 0)
                .and_then(|t| t.and_local_timezone(ist).single())
                .map(|t| t.timestamp())
        };
        (at(9)?, at(17)?)
    } else {
        (d.session_start?, d.session_end?)
    };
    let n = now.timestamp();
    // Only today's session: started, and not more than 12 hours ago.
    if n < start || n - start > 12 * 3600 {
        return None;
    }
    let bars: Vec<Bar> = d
        .points
        .iter()
        .filter(|p| p.t >= start && p.t < end && p.t + 300 <= n && p.close > 0.0)
        .map(|p| Bar {
            minute: ((p.t - start) / 60) as u32,
            open: p.open,
            high: p.high,
            low: p.low,
            close: p.close,
            volume: if p.volume > 0 { p.volume as f64 } else { 1.0 },
        })
        .collect();
    let date = DateTime::from_timestamp(start, 0)?.date_naive().to_string();
    Some((bars, (end - start) / 60, n >= end, date))
}

/// Whether this market, rule and side lost money reliably in the 60-session test (t ≤ −2 over
/// days, `intraday.json`).
fn lost(market: &str, rule: &str, side: gm_domain::analysis::intraday::Side) -> bool {
    lost_side(
        market,
        rule,
        &serde_json::to_value(side).unwrap_or_default(),
    )
}

/// The same for a recorded row ("long"/"short"), so the last session hides what the live list
/// hides (0.33).
pub(crate) fn lost_row(market: &str, row: &Value) -> bool {
    row["rule"]
        .as_str()
        .is_some_and(|rule| lost_side(market, rule, &row["side"]))
}

fn lost_side(market: &str, rule: &str, side: &Value) -> bool {
    static STUDY: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    let study = STUDY
        .get_or_init(|| serde_json::from_str(include_str!("intraday.json")).unwrap_or_default());
    study["rows"].as_array().into_iter().flatten().any(|r| {
        r["market"] == market
            && r["rule"] == rule
            && r["side"] == *side
            && r["t"].as_f64().is_some_and(|t| t <= -2.0)
    })
}

async fn scan(state: &AppState) {
    let now = Utc::now();
    let mut markets: BTreeMap<&'static str, Vec<Value>> = BTreeMap::new();
    let mut finished: Vec<(&'static str, String, Value)> = Vec::new();
    for (market, sym, name) in watched(state) {
        let Ok(d) = state.yahoo.intraday(&sym, "5d").await else {
            continue;
        };
        let Some((bars, length, ended, date)) = today(market, &d, now) else {
            continue;
        };
        let exit = (length - EXIT_BEFORE).max(0) as u32;
        let last = bars.last().map(|b| b.close);
        for (rule, f) in RULES {
            let Some(t) = f(&bars, exit) else { continue };
            let done = ended || t.stopped || bars.last().is_some_and(|b| b.minute >= exit);
            let row = json!({
                "symbol": sym, "name": name, "rule": rule, "side": t.side, "minute": t.minute,
                "entry": t.entry, "stop": t.stop, "now": last, "so_far": t.net(cost(market)),
                "stopped": t.stopped, "done": done, "exit_minute": exit, "date": date,
            });
            if ended {
                finished.push((market, date.clone(), row.clone()));
            }
            // Recorded either way, but not shown as a signal where its own test lost money
            // reliably (0.32): e.g. every currency opening range and VWAP pullback.
            if !lost(market, rule, t.side) {
                markets.entry(market).or_default().push(row);
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
    let mut live = state.intraday.write().expect("intraday lock");
    // Each ended session's trades go to the record once.
    if let Some(dir) = &state.data_dir {
        let mut lines = String::new();
        for (market, date, row) in &finished {
            if !live.recorded.contains(&(*market, date.clone())) {
                lines += &format!("{}\n", json!({"market": market, "row": row}));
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
    for (market, date, _) in finished {
        live.recorded.insert((market, date));
    }
    live.at = Some(now);
    live.markets = markets;
}

pub(crate) fn spawn(state: AppState) {
    // Sessions already in the record are not written again after a restart.
    if let Some(dir) = &state.data_dir
        && let Ok(text) = std::fs::read_to_string(dir.join(RECORD))
    {
        let mut live = state.intraday.write().expect("intraday lock");
        for v in text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        {
            let market = match v["market"].as_str() {
                Some("NSE") => "NSE",
                Some("US") => "US",
                Some("FX") => "FX",
                _ => continue,
            };
            if let Some(d) = v["row"]["date"].as_str() {
                live.recorded.insert((market, d.to_string()));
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

/// The live record: per market, rule and side, the finished trades' count, average after costs
/// and share that made money.
pub(crate) fn record(state: &AppState) -> Vec<Value> {
    let Some(dir) = &state.data_dir else {
        return Vec::new();
    };
    let text = std::fs::read_to_string(dir.join(RECORD)).unwrap_or_default();
    let mut by: BTreeMap<(String, String, String), Vec<f64>> = BTreeMap::new();
    for v in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        let r = &v["row"];
        if let Some(x) = r["so_far"].as_f64() {
            by.entry((
                v["market"].as_str().unwrap_or("").into(),
                r["rule"].as_str().unwrap_or("").into(),
                r["side"].as_str().unwrap_or("").into(),
            ))
            .or_default()
            .push(x);
        }
    }
    by.into_iter()
        .map(|((market, rule, side), v)| {
            let n = v.len() as f64;
            json!({"market": market, "rule": rule, "side": side, "trades": v.len(),
                "mean": v.iter().sum::<f64>() / n, "win": v.iter().filter(|x| **x > 0.0).count() as f64 / n})
        })
        .collect()
}

/// `GET /api/v1/intraday_signals`: today's signals per market, the live record, the 60-session test.
pub(crate) async fn route(State(state): State<AppState>) -> Json<Value> {
    let live = state.intraday.read().expect("intraday lock").clone();
    Json(json!({
        "at": live.at,
        "markets": live.markets,
        "record": record(&state),
        "study": serde_json::from_str::<Value>(include_str!("intraday.json")).unwrap_or_default(),
        "warning": SEBI,
    }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn rules_that_lost_reliably_are_not_shown_live() {
        use gm_domain::analysis::intraday::Side;
        assert!(super::lost("FX", "Opening range, 15 minutes", Side::Long));
        assert!(super::lost(
            "NSE",
            "VWAP pullback from 90 minutes",
            Side::Long
        ));
        assert!(!super::lost("NSE", "Opening range, 15 minutes", Side::Long));
        assert!(!super::lost("US", "Opening range, 15 minutes", Side::Short));
    }
}
