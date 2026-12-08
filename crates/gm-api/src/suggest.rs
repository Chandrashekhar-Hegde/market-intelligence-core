//! "Buy today" from the whole NSE (0.26), each with its reasons from four sides: the maths, the
//! news, the market and the company.
//!
//! - **Candidates:** every liquid NSE share (passes the safety checks, no ETFs) whose lean is Buy
//!   now (rising and calm, today's news applied), ranked by the year's rise to a month ago (the
//!   ranking NSE's study backs, `MOMENTUM_EVIDENCE`).
//! - **The company side** reads each candidate (`company::read`); a share with a red flag is left
//!   out and named, because a red flag holds a share back.
//! - **Built** every 2 minutes in the background, so the home screen never waits on Yahoo.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::{Json, extract::State};
use gm_domain::analysis::{lean::Action, screen::Verdict};

use crate::AppState;

pub type Shared = Arc<Mutex<Option<(Instant, serde_json::Value)>>>;

/// Shares offered under "Buy today", and how many candidates are read to find them.
const SHOW: usize = 10;
const READ: usize = 16;
const EVERY: Duration = Duration::from_secs(120);

/// The lean's NSE record (`bin/lean_study`, 0.26), quoted on every Buy today line.
const BUY_RECORD: &str = "On NSE since 2016, shares rising and calm like this beat the average share by 0.55% a month (t 2.2), in both halves of the decade. A lean, not a proven edge.";

/// NIFTY 50 against its 200-day average, and the small-cap cycle, from the stored index closes.
fn market(store: &crate::exchange::Store) -> (i8, String) {
    let nifty: Vec<f64> = store.indices.values().map(|v| v[0]).collect();
    let small: Vec<f64> = store.indices.values().map(|v| v[1]).collect();
    let trend = (nifty.len() >= 200).then(|| {
        let avg = nifty[nifty.len() - 200..].iter().sum::<f64>() / 200.0;
        nifty[nifty.len() - 1] / avg - 1.0
    });
    let cycle = gm_domain::analysis::penny::cycle(&small);
    match (trend, cycle) {
        (Some(t), Some(c)) => (
            if t > 0.0 { 1 } else { -1 },
            format!(
                "NIFTY 50 is {:.1}% {} its 200-day average; small caps are {:.0}% under their 2-year high.",
                t.abs() * 100.0,
                if t > 0.0 { "above" } else { "below" },
                -c.fall_from_high * 100.0
            ),
        ),
        _ => (0, "The market's trend is still loading.".to_string()),
    }
}

/// Builds the suggestions now.
pub async fn build(state: &AppState) -> serde_json::Value {
    let overlay = crate::news_move::nse_overlay(state).await;
    let (candidates, market_side) = {
        let guard = state.exchange.read().expect("exchange lock");
        let (store, screened) = &*guard;
        let mut c: Vec<_> = screened
            .iter()
            .filter(|s| s.verdict == Verdict::Consider && !s.etf)
            .filter(|s| overlay.get(&s.symbol).map(|o| o.action).or(s.lean) == Some(Action::BuyNow))
            .filter(|s| s.momentum_12_1.is_some())
            .collect();
        c.sort_by(|a, b| {
            b.momentum_12_1
                .unwrap_or(0.0)
                .total_cmp(&a.momentum_12_1.unwrap_or(0.0))
        });
        let picked: Vec<(String, String, f64, f64, serde_json::Value)> = c
            .iter()
            .take(READ)
            .filter_map(|s| {
                let pts = store.series.get(&s.symbol)?;
                let lean = crate::exchange::lean_now(pts, None, store.days.last().copied());
                let name = store
                    .names
                    .get(&s.symbol)
                    .cloned()
                    .unwrap_or_else(|| s.symbol.clone());
                Some((
                    s.symbol.clone(),
                    name,
                    s.last_close,
                    s.momentum_12_1.unwrap_or(0.0),
                    lean,
                ))
            })
            .collect();
        (picked, market(store))
    };
    let mut buy = Vec::new();
    let mut held_back = Vec::new();
    for chunk in candidates.chunks(4) {
        let reads = futures_util::future::join_all(chunk.iter().map(|(sym, ..)| async move {
            crate::company::read(state, &format!("{sym}.NS")).await
        }))
        .await;
        for ((sym, name, price, momentum, lean), (profile, _facts, _events, view)) in
            chunk.iter().zip(reads)
        {
            let company_text = view
                .red_flags
                .first()
                .or_else(|| view.reasons.iter().find(|r| r.direction > 0))
                .or_else(|| view.reasons.first())
                .map(|r| r.text.clone())
                .unwrap_or_else(|| "nothing notable in its numbers or announcements".to_string());
            let news = overlay
                .get(sym)
                .and_then(|o| o.driver.as_ref().map(|d| d.words.clone()));
            let sides = serde_json::json!([
                {"side": "Maths", "direction": 1, "rung": "lean",
                 "text": format!("Rising and calm; up {:.0}% over the year to a month ago. {BUY_RECORD}", momentum * 100.0)},
                {"side": "News", "direction": if news.is_some() { -1 } else { 0 }, "rung": "untested",
                 "text": news.unwrap_or_else(|| "No news against it today.".to_string())},
                {"side": "Market", "direction": market_side.0, "rung": "context", "text": market_side.1},
                {"side": "Company", "direction": view.direction, "rung": "untested", "text": company_text,
                 "industry": profile.as_ref().and_then(|p| p.industry.clone())},
            ]);
            let row = serde_json::json!({
                "symbol": sym, "name": name, "price": price, "momentum": momentum,
                "exit": lean["exit"], "sides": sides,
            });
            if view.red_flags.is_empty() {
                buy.push(row);
            } else {
                held_back.push(row);
            }
        }
    }
    buy.truncate(SHOW);
    serde_json::json!({
        "built_at": chrono::Utc::now(),
        "buy": buy,
        "held_back": held_back,
        "market": {"direction": market_side.0, "text": market_side.1},
        "how": "Every liquid NSE share leaning Buy now (rising and calm), ranked by the year's rise to a month ago; each company read for red flags, and a share with one is held back.",
    })
}

/// Rebuilds every 2 minutes.
pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        loop {
            let v = build(&state).await;
            *state.suggest.lock().expect("suggest lock") = Some((Instant::now(), v));
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// `GET /api/v1/suggest`: the latest build (built now if there is none yet).
pub async fn route(State(state): State<AppState>) -> Json<serde_json::Value> {
    let cached = state
        .suggest
        .lock()
        .expect("suggest lock")
        .as_ref()
        .map(|(_, v)| v.clone());
    match cached {
        Some(v) => Json(v),
        None => {
            let v = build(&state).await;
            *state.suggest.lock().expect("suggest lock") = Some((Instant::now(), v.clone()));
            Json(v)
        }
    }
}
