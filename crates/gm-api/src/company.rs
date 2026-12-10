//! The company side (0.26): every NSE announcement kept as it arrives (NSE's feed holds about ten
//! hours), and `/api/v1/company`, which puts a company's numbers (Yahoo) beside its
//! announcements and reads them into reasons for and against (`analysis::company_view`).
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use axum::{
    Json,
    extract::{Query, State},
};
use gm_domain::analysis::business;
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

/// Every company's business numbers read so far, by NSE symbol: (industry, numbers, read at in
/// seconds since the epoch). Its industries' medians are the yardstick for each company (0.27).
pub type Book = Arc<Mutex<HashMap<String, (String, business::Numbers, i64)>>>;
const BOOK_FILE: &str = "companies.json";
/// The sweep reads one company this often, and rereads one after a week.
const SWEEP_PACE: std::time::Duration = std::time::Duration::from_secs(4);
const STALE_SECS: i64 = 7 * 24 * 3600;

fn numbers_of(p: &gm_integrations::yahoo::CompanyProfile) -> business::Numbers {
    business::Numbers {
        ebitda_margin: p.business.ebitda_margin,
        revenue_growth: p.revenue_growth,
        roe: p.business.roe,
        ev_to_ebitda: p.business.ev_to_ebitda,
        profit_margin: p.profit_margin,
        free_cash_flow: p.business.free_cash_flow,
    }
}

/// Adds a company read from Yahoo to the book (any read: a page opened, a suggestion, the sweep).
fn remember(state: &AppState, symbol: &str, p: &gm_integrations::yahoo::CompanyProfile) {
    let Some(key) = p.business.industry_key.clone() else {
        return;
    };
    state.business_book.lock().expect("book lock").insert(
        symbol.trim_end_matches(".NS").to_string(),
        (key, numbers_of(p), chrono::Utc::now().timestamp()),
    );
}

/// The business side: its numbers, its industry's medians (others only) and their reading.
pub fn business_of(
    state: &AppState,
    symbol: &str,
    p: &gm_integrations::yahoo::CompanyProfile,
) -> (business::Numbers, business::Peers, company_view::View) {
    let me = numbers_of(p);
    let bare = symbol.trim_end_matches(".NS").trim_end_matches(".BO");
    let others: Vec<business::Numbers> =
        p.business
            .industry_key
            .as_ref()
            .map_or_else(Vec::new, |key| {
                state
                    .business_book
                    .lock()
                    .expect("book lock")
                    .iter()
                    .filter(|(s, (k, _, _))| k == key && s.as_str() != bare)
                    .map(|(_, (_, n, _))| n.clone())
                    .collect()
            });
    let peers = business::peers(&others);
    let view = business::view(&me, &peers);
    (me, peers, view)
}

/// The book from the data volume.
pub fn load_book(state: &AppState) {
    let Some(dir) = &state.data_dir else { return };
    if let Ok(text) = std::fs::read_to_string(dir.join(BOOK_FILE))
        && let Ok(book) = serde_json::from_str(&text)
    {
        *state.business_book.lock().expect("book lock") = book;
    }
}

fn save_book(state: &AppState) {
    let Some(dir) = &state.data_dir else { return };
    let text =
        serde_json::to_string(&*state.business_book.lock().expect("book lock")).unwrap_or_default();
    if let Err(error) = std::fs::write(dir.join(BOOK_FILE), text) {
        tracing::warn!(%error, "company book not saved");
    }
}

/// Reads every screened NSE company's numbers at a polite pace, rereading each after a week, so
/// every industry has its medians.
pub fn spawn_sweep(state: AppState) {
    tokio::spawn(async move {
        loop {
            let due: Vec<String> = {
                let now = chrono::Utc::now().timestamp();
                let book = state.business_book.lock().expect("book lock");
                let guard = state.exchange.read().expect("exchange lock");
                guard
                    .1
                    .iter()
                    .filter(|s| !s.etf)
                    .map(|s| s.symbol.clone())
                    .filter(|s| book.get(s).is_none_or(|(_, _, at)| now - at > STALE_SECS))
                    .collect()
            };
            tracing::info!(due = due.len(), "company sweep starting");
            let mut failed = 0usize;
            for (k, sym) in due.iter().enumerate() {
                match state.yahoo.company(&format!("{sym}.NS")).await {
                    Ok(p) => remember(&state, sym, &p),
                    Err(error) => {
                        failed += 1;
                        if failed <= 3 {
                            tracing::warn!(%error, sym, "company sweep: read failed");
                        }
                    }
                }
                if k % 50 == 49 {
                    save_book(&state);
                    tracing::info!(read = k + 1, failed, "company sweep");
                }
                tokio::time::sleep(SWEEP_PACE).await;
            }
            save_book(&state);
            tokio::time::sleep(std::time::Duration::from_secs(6 * 3600)).await;
        }
    });
}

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
    let business = profile.as_deref().map(|p| {
        let (numbers, peers, view) = business_of(&state, &symbol, p);
        serde_json::json!({"numbers": numbers, "peers": peers, "view": view, "industry": p.industry})
    });
    Ok(Json(serde_json::json!({
        "symbol": symbol,
        "business": business,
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
    if let Some(p) = &profile {
        remember(state, symbol, p);
    }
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
