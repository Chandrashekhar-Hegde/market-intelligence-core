//! The company side (0.26): every NSE announcement kept as it arrives (NSE's feed holds about ten
//! hours), and `/api/v1/company`, which puts a company's numbers (Yahoo) beside its
//! announcements and reads them into reasons for and against (`analysis::company_view`).
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use axum::{
    Json,
    extract::{Query, State},
};
use gm_domain::analysis::company_view::{self, Event, Facts};
use serde::Deserialize;

use crate::{ApiError, AppState};

const FILE: &str = "company_events.jsonl";
const EVERY: std::time::Duration = std::time::Duration::from_secs(120);
/// The most announcements kept in memory (newest kept).
const KEEP: usize = 50_000;

#[derive(Default)]
pub struct Store {
    /// Newest last.
    events: Vec<Event>,
    seen: HashSet<String>,
}

pub type Shared = Arc<Mutex<Store>>;

/// The kept announcements, from the data volume.
pub fn load(state: &AppState) {
    let Some(dir) = &state.data_dir else { return };
    let text = std::fs::read_to_string(dir.join(FILE)).unwrap_or_default();
    let mut s = state.company_events.lock().expect("company lock");
    for e in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Event>(l).ok())
    {
        if s.seen.insert(e.url.clone()) {
            s.events.push(e);
        }
    }
    tracing::info!(events = s.events.len(), "company announcements loaded");
}

/// New announcements from the feed: kept in memory and appended to the volume.
pub fn record(state: &AppState, stories: &[gm_integrations::news::Story]) -> usize {
    let mut new: Vec<Event> = Vec::new();
    {
        let mut s = state.company_events.lock().expect("company lock");
        for st in stories {
            let Some(e) = company_view::from_nse(
                &st.title,
                &st.url,
                st.summary.as_deref().unwrap_or(""),
                &st.seen_at.to_rfc3339(),
            ) else {
                continue;
            };
            if s.seen.insert(e.url.clone()) {
                new.push(e.clone());
                s.events.push(e);
            }
        }
        let n = s.events.len();
        if n > KEEP {
            s.events.drain(..n - KEEP);
        }
    }
    if let (Some(dir), false) = (&state.data_dir, new.is_empty()) {
        use std::io::Write;
        let lines: String = new
            .iter()
            .filter_map(|e| serde_json::to_string(e).ok())
            .map(|l| l + "\n")
            .collect();
        if let Err(error) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(FILE))
            .and_then(|mut f| f.write_all(lines.as_bytes()))
        {
            tracing::warn!(%error, "could not keep company announcements");
        }
    }
    new.len()
}

/// Reads NSE's announcements feed every 2 minutes (the news client caches it for the desk too).
pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        loop {
            for (name, got) in state.news.feeds().await {
                if name == gm_integrations::news::NSE_ANNOUNCEMENTS
                    && let Ok(stories) = got
                {
                    let n = record(&state, &stories);
                    if n > 0 {
                        tracing::info!(new = n, "company announcements kept");
                    }
                }
            }
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// A share's announcements, newest first.
pub fn events_for(state: &AppState, symbol: &str) -> Vec<Event> {
    let bare = symbol
        .trim_end_matches(".NS")
        .trim_end_matches(".BO")
        .to_ascii_uppercase();
    let s = state.company_events.lock().expect("company lock");
    s.events
        .iter()
        .rev()
        .filter(|e| e.symbol == bare)
        .cloned()
        .collect()
}

/// Total debt over the year before's, minus 1, from the annual statements.
fn debt_change(f: &gm_integrations::yahoo::Fundamentals) -> Option<f64> {
    let debts: Vec<f64> = f
        .annual
        .iter()
        .filter_map(|p| p.values.get("TotalDebt").copied())
        .collect();
    let (prev, last) = (debts.get(debts.len().checked_sub(2)?)?, debts.last()?);
    (*prev > 0.0).then(|| last / prev - 1.0)
}

#[derive(Debug, Deserialize)]
pub struct CompanyQuery {
    symbol: String,
}

/// `GET /api/v1/company?symbol=`: what the company does, its numbers, its announcements, and the
/// reasons they give for and against.
pub async fn route(
    State(state): State<AppState>,
    Query(q): Query<CompanyQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let symbol = gm_integrations::yahoo::validate_symbol(&q.symbol).map_err(ApiError::provider)?;
    let (profile, facts, events, view) = read(&state, &symbol).await;
    Ok(Json(serde_json::json!({
        "symbol": symbol,
        "profile": profile.as_deref(),
        "facts": facts,
        "events": events.iter().take(30).collect::<Vec<_>>(),
        "view": view,
        "sources": {
            "numbers": "Yahoo Finance (quoteSummary and statements)",
            "announcements": "NSE corporate announcements, kept as they arrive",
        },
    })))
}

type Read = (
    Option<Arc<gm_integrations::yahoo::CompanyProfile>>,
    Facts,
    Vec<Event>,
    company_view::View,
);

/// A company's profile, numbers, announcements and view (the route and suggestions share it).
pub async fn read(state: &AppState, symbol: &str) -> Read {
    let (profile, fundamentals) = tokio::join!(
        state.yahoo.company(symbol),
        state.yahoo.fundamentals(symbol)
    );
    let profile = profile.ok();
    let fundamentals = fundamentals.ok();
    let events = events_for(state, symbol);
    let today = chrono::Utc::now().date_naive();
    let recent_trades = profile.as_ref().map_or(0, |p| {
        p.insider_trades
            .iter()
            .filter(|t| {
                t.date
                    .as_deref()
                    .and_then(|d| d.parse::<chrono::NaiveDate>().ok())
                    .is_some_and(|d| (today - d).num_days() <= 90)
            })
            .count()
    });
    let facts = Facts {
        revenue_growth: profile.as_ref().and_then(|p| p.revenue_growth),
        earnings_growth: profile.as_ref().and_then(|p| p.earnings_growth),
        profit_margin: profile.as_ref().and_then(|p| p.profit_margin),
        debt_to_equity: profile.as_ref().and_then(|p| p.debt_to_equity),
        debt_change: fundamentals.as_deref().and_then(debt_change),
        insiders_held: profile.as_ref().and_then(|p| p.insiders_held),
        insider_trades_90d: recent_trades,
        financial: profile.as_ref().and_then(|p| p.sector.as_deref()) == Some("Financial Services"),
    };
    let view = company_view::view(&facts, &events);
    (profile, facts, events, view)
}
