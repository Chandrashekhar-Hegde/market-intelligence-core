//! "Day trade today" (0.24, #313): the picks of `gm_domain::analysis::day_trade` each session,
//! their live results, and their record.
//!
//! - At 09:21 IST (or on the first minute after, if the server started later) the
//!   `day_trade::UNIVERSE` most traded NSE shares are scanned on Yahoo's 1-minute bars.
//! - `/api/v1/daytrade` follows each pick on the same bars (cached 30 s).
//! - After 15:31 each pick's final result is appended to `day_trades.jsonl` on the data volume,
//!   and the record is read from it.
use std::sync::{Arc, Mutex};

use axum::{Json, extract::State};
use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use gm_domain::analysis::day_trade::{self, Minute, Order, Progress};
use gm_domain::analysis::screen::Verdict;
use serde::{Deserialize, Serialize};

use crate::{ApiError, AppState};

/// The study behind the rule (`bin/day_trade`, run on 10 years of NSE files and Yahoo bars).
const STUDY: &str = include_str!("day_trade.json");
const RECORD_FILE: &str = "day_trades.jsonl";
const CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pick {
    pub symbol: String,
    pub name: String,
    pub order: Order,
}

/// One finished pick, as kept on the volume.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Kept {
    date: NaiveDate,
    #[serde(flatten)]
    pick: Pick,
    progress: Progress,
}

#[derive(Debug, Default)]
pub struct Board {
    date: Option<NaiveDate>,
    scanned_at: Option<DateTime<Utc>>,
    scanned: usize,
    /// False on a weekday NSE didn't trade.
    session: bool,
    picks: Vec<Pick>,
    /// Shares that gapped down on a day the market didn't: shown, not picked (0.26).
    solo: Vec<Pick>,
    /// The share of scanned shares that opened 1% or more lower.
    breadth: f64,
    kept: bool,
}

pub type Shared = Arc<Mutex<Board>>;

/// The time in India. `GM_DAYTRADE_AT=2026-12-07T12:00:00` pretends it is that moment, to check
/// the scan on a past session's bars (Yahoo's 1-minute bars are of the last session).
fn ist_now() -> chrono::NaiveDateTime {
    std::env::var("GM_DAYTRADE_AT")
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or_else(|| (Utc::now() + chrono::Duration::minutes(330)).naive_utc())
}

fn at(h: u32, m: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, m, 0).expect("valid time")
}

/// Today's 1-minute bars of `symbol` in IST minutes and Yahoo's previous close (which allows for
/// a split or bonus that day, unlike the store's last close), or None when its last session
/// isn't `today`.
async fn bars_today(
    state: &AppState,
    symbol: &str,
    today: NaiveDate,
) -> Option<(Vec<Minute>, Option<f64>)> {
    let data = state.yahoo.intraday(symbol, "1d").await.ok()?;
    let bars: Vec<Minute> = data
        .points
        .iter()
        .filter_map(|p| {
            let t = DateTime::from_timestamp(p.t + 330 * 60, 0)?.naive_utc();
            (t.date() == today).then(|| Minute {
                minute: chrono::Timelike::hour(&t) * 60 + chrono::Timelike::minute(&t),
                open: p.open,
                high: p.high,
                low: p.low,
                close: p.close,
            })
        })
        .collect();
    (!bars.is_empty()).then_some((bars, data.previous_close))
}

async fn minutes(state: &AppState, symbol: &str, today: NaiveDate) -> Option<Vec<Minute>> {
    bars_today(state, symbol, today).await.map(|s| s.0)
}

/// The scan: the most traded shares that passed the safety checks, their last close from the
/// store (yesterday's, as the store reads NSE's file after the close), and today's bars.
async fn scan(state: &AppState, today: NaiveDate) {
    let universe: Vec<(String, String, f64)> = {
        let guard = state.exchange.read().expect("exchange lock");
        let (store, screened) = &*guard;
        let mut liquid: Vec<_> = screened
            .iter()
            .filter(|s| s.verdict == Verdict::Consider && !s.etf)
            .collect();
        liquid.sort_by(|a, b| b.median_value.total_cmp(&a.median_value));
        // Yesterday's close: each share's last close before today (the store may already hold
        // today's file when the scan runs after the close).
        let before = store.days.partition_point(|d| *d < today) as u32;
        liquid
            .iter()
            .filter_map(|s| {
                let prev = store
                    .series
                    .get(&s.symbol)?
                    .iter()
                    .rev()
                    .find(|p| p.0 < before)?
                    .1 as f64;
                let name = store
                    .names
                    .get(&s.symbol)
                    .cloned()
                    .unwrap_or_else(|| s.symbol.clone());
                Some((s.symbol.clone(), name, prev))
            })
            .take(day_trade::UNIVERSE)
            .collect()
    };
    if universe.is_empty() {
        return;
    }
    // NIFTY's bars say whether NSE trades today (a holiday repeats the last session).
    let session = minutes(state, "^NSEI", today).await.is_some();
    let mut picks = Vec::new();
    let mut gaps = Vec::new();
    if session {
        for chunk in universe.chunks(4) {
            let got =
                futures_util::future::join_all(chunk.iter().map(|(sym, name, prev)| async move {
                    let (bars, yahoo_prev) = bars_today(state, &format!("{sym}.NS"), today).await?;
                    let prev = yahoo_prev.unwrap_or(*prev);
                    let gap = bars.first().map(|b| b.open / prev - 1.0);
                    let order = day_trade::order(prev, &bars, crate::lean::CAPITAL);
                    Some((
                        gap,
                        order.map(|order| Pick {
                            symbol: sym.clone(),
                            name: name.clone(),
                            order,
                        }),
                    ))
                }))
                .await;
            for (gap, pick) in got.into_iter().flatten() {
                gaps.extend(gap);
                picks.extend(pick);
            }
        }
        picks.sort_by(|a, b| a.order.gap.total_cmp(&b.order.gap));
    }
    // A share that gaps down on its own kept falling: picks only on a market-wide gap-down.
    let market_wide = day_trade::market_wide(&gaps);
    let breadth = gaps
        .iter()
        .filter(|g| **g <= -day_trade::BREADTH_GAP)
        .count() as f64
        / gaps.len().max(1) as f64;
    let solo = if market_wide {
        Vec::new()
    } else {
        std::mem::take(&mut picks)
    };
    tracing::info!(
        scanned = universe.len(),
        picks = picks.len(),
        session,
        "day-trade scan"
    );
    *state.day_trades.lock().expect("day trades lock") = Board {
        date: Some(today),
        scanned_at: Some(Utc::now()),
        scanned: universe.len(),
        session,
        picks,
        solo,
        breadth,
        kept: false,
    };
}

/// Each pick's result so far (or final), from today's bars.
async fn follow(state: &AppState, today: NaiveDate, picks: &[Pick]) -> Vec<Option<Progress>> {
    let mut out = Vec::new();
    for p in picks {
        let bars = minutes(state, &format!("{}.NS", p.symbol), today).await;
        out.push(bars.and_then(|b| day_trade::progress(&p.order, &b)));
    }
    out
}

/// After the close: each pick's final result, appended once to the record.
async fn keep(state: &AppState, today: NaiveDate) {
    let picks = {
        let board = state.day_trades.lock().expect("day trades lock");
        if board.kept || board.date != Some(today) {
            return;
        }
        board.picks.clone()
    };
    let results = follow(state, today, &picks).await;
    if let Some(dir) = &state.data_dir {
        let lines: String = picks
            .into_iter()
            .zip(results)
            .filter_map(|(pick, progress)| {
                Some(
                    serde_json::to_string(&Kept {
                        date: today,
                        pick,
                        progress: progress?,
                    })
                    .ok()?
                        + "\n",
                )
            })
            .collect();
        use std::io::Write;
        let wrote = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(RECORD_FILE))
            .and_then(|mut f| f.write_all(lines.as_bytes()));
        if let Err(error) = wrote {
            tracing::warn!(%error, "could not keep the day's day-trade results");
            return;
        }
    }
    state.day_trades.lock().expect("day trades lock").kept = true;
}

fn kept(state: &AppState) -> Vec<Kept> {
    let Some(dir) = &state.data_dir else {
        return Vec::new();
    };
    std::fs::read_to_string(dir.join(RECORD_FILE))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// Scans once a session after 09:21 IST and keeps the results after 15:31, on weekdays.
pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        loop {
            let now = ist_now();
            let today = now.date();
            let weekday = !matches!(
                chrono::Datelike::weekday(&today),
                chrono::Weekday::Sat | chrono::Weekday::Sun
            );
            let scanned = state.day_trades.lock().expect("day trades lock").date == Some(today);
            if weekday && now.time() >= at(9, 21) && now.time() < at(15, 20) && !scanned {
                scan(&state, today).await;
            }
            if now.time() >= at(15, 31) {
                keep(&state, today).await;
            }
            tokio::time::sleep(CHECK_EVERY).await;
        }
    });
}

/// `GET /api/v1/daytrade`: today's picks with their live results, or the last session's.
pub async fn route(State(state): State<AppState>) -> Result<Json<serde_json::Value>, ApiError> {
    let now = ist_now();
    let today = now.date();
    let (date, scanned_at, scanned, session, picks, solo, breadth) = {
        let b = state.day_trades.lock().expect("day trades lock");
        (
            b.date,
            b.scanned_at,
            b.scanned,
            b.session,
            b.picks.clone(),
            b.solo.clone(),
            b.breadth,
        )
    };
    let history = kept(&state);
    let results: Vec<f64> = history.iter().map(|k| k.progress.result).collect();
    let (n, won, mean) = day_trade::record(&results);
    let since = history.first().map(|k| k.date);
    let (status, rows) = if date == Some(today) && session {
        let progress = follow(&state, today, &picks).await;
        let rows: Vec<serde_json::Value> = picks
            .iter()
            .zip(progress)
            .map(|(p, pr)| serde_json::json!({ "symbol": p.symbol, "name": p.name, "order": p.order, "progress": pr }))
            .collect();
        (
            if now.time() < at(15, 20) {
                "open"
            } else {
                "closed"
            },
            rows,
        )
    } else {
        // Before 09:21, on a holiday or at the weekend: the last kept session.
        let last = history.last().map(|k| k.date);
        let rows = history
            .iter()
            .filter(|k| Some(k.date) == last)
            .map(|k| serde_json::json!({ "symbol": k.pick.symbol, "name": k.pick.name, "order": k.pick.order, "progress": k.progress, "date": k.date }))
            .collect();
        (
            if date == Some(today) {
                "no_session"
            } else {
                "before"
            },
            rows,
        )
    };
    let study: serde_json::Value = serde_json::from_str(STUDY).unwrap_or_default();
    let at_0920 = study["at_5m"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find(|r| {
                r["rule"] == "Opened 2%+ lower (buy)"
                    && r["entry"] == "09:20"
                    && r["stop"] == day_trade::STOP
            })
        })
        .cloned();
    Ok(Json(serde_json::json!({
        "status": status,
        "date": date,
        "scanned_at": scanned_at,
        "scanned": scanned,
        "picks": rows,
        // A market-wide gap-down or not, and the shares that fell on their own (not picked).
        "breadth": breadth,
        "market_wide": breadth >= day_trade::BREADTH,
        "solo": solo.iter().map(|p| serde_json::json!({"symbol": p.symbol, "name": p.name, "gap": p.order.gap})).collect::<Vec<_>>(),
        "rule": {
            "gap": day_trade::GAP, "stop": day_trade::STOP, "universe": day_trade::UNIVERSE,
            "breadth": day_trade::BREADTH,
            "entry": "09:20", "exit": "15:20", "capital": crate::lean::CAPITAL,
            "risk": gm_domain::analysis::sizing::RISK_NORMAL, "cost": gm_domain::asset::EQUITY_INTRADAY.rate,
        },
        "study": { "at_0920": at_0920, "as_of": study["as_of"] },
        "record": { "since": since, "picks": n, "won": won, "mean": mean },
    })))
}
