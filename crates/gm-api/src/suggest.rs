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
        let picked: Vec<String> = c.iter().take(READ).map(|s| s.symbol.clone()).collect();
        (picked, crate::why::market(store))
    };
    let mut buy = Vec::new();
    let mut held_back = Vec::new();
    for chunk in candidates.chunks(4) {
        let reads = futures_util::future::join_all(
            chunk
                .iter()
                .map(|sym| crate::why::read(state, sym, &overlay)),
        )
        .await;
        for w in reads.into_iter().flatten() {
            let row = serde_json::json!({
                "symbol": w.symbol, "name": w.name, "price": w.price, "momentum": w.momentum,
                "exit": w.exit, "sides": w.sides,
            });
            if w.red_flag {
                held_back.push(row)
            } else {
                buy.push(row)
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
