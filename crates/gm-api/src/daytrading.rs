//! `GET /api/v1/daytrading` (0.31): everything about short-term trading in one answer, so the Day
//! trading screen always has something true to show, sessions open or not.
//! - **Intraday** (5-minute bars, `intraday.rs`): today's signals while a session runs; otherwise
//!   the last recorded session's signals and how each ended; the live record; the 60-session test.
//! - **Structure** (daily→1h, 4h→15m, 1h→5m, `structure.rs`): today's reads, the last scored
//!   session, the record, the 72-variant test.
//! - **Indicators** (5m to 4h, `bin/indicators`, 0.31): the seven classic rules' test.
//! - **Open to close** (`day_trade.rs`): the 09:20 day trade's board, which already falls back to
//!   the last session's picks.
use std::collections::BTreeMap;

use axum::{Json, extract::State};
use serde_json::{Value, json};

use crate::AppState;

/// The latest recorded session per market from a JSONL record: (market, session date, row).
fn last_sessions(
    state: &AppState,
    file: &str,
    pick: impl Fn(&Value) -> Option<(String, String, Value)>,
) -> BTreeMap<String, Value> {
    let Some(dir) = &state.data_dir else {
        return BTreeMap::new();
    };
    let text = std::fs::read_to_string(dir.join(file)).unwrap_or_default();
    let mut by: BTreeMap<String, (String, Vec<Value>)> = BTreeMap::new();
    for v in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        let Some((market, date, row)) = pick(&v) else {
            continue;
        };
        let e = by
            .entry(market)
            .or_insert_with(|| (date.clone(), Vec::new()));
        if date > e.0 {
            *e = (date, vec![row]);
        } else if date == e.0 {
            e.1.push(row);
        }
    }
    by.into_iter()
        .map(|(m, (date, rows))| (m, json!({"date": date, "rows": rows})))
        .collect()
}

pub(crate) async fn route(State(state): State<AppState>) -> Json<Value> {
    let intraday = state.intraday.read().expect("intraday lock").clone();
    let structure = state.structure.read().expect("structure lock").clone();
    // The last session hides what the live list hides: rules and pairs whose test lost money
    // reliably are recorded and scored, not shown (0.32, applied here in 0.33).
    let so_far = crate::intraday::record(&state);
    let intraday_last = last_sessions(&state, "intraday.jsonl", |v| {
        let row = &v["row"];
        if crate::intraday::lost_row(v["market"].as_str()?, row, &so_far) {
            return None;
        }
        Some((
            v["market"].as_str()?.to_string(),
            row["date"].as_str()?.to_string(),
            row.clone(),
        ))
    });
    let structure_last = last_sessions(&state, "structure.jsonl", |v| {
        // The scored setups are 1h→5m reads.
        if crate::structure::lost(v["market"].as_str()?, "1h→5m") {
            return None;
        }
        let t = v["score"]["t"].as_i64()?;
        let date = chrono::DateTime::from_timestamp(t, 0)?
            .date_naive()
            .to_string();
        Some((
            v["market"].as_str()?.to_string(),
            date,
            json!({"symbol": v["symbol"], "t": t, "ret": v["score"]["ret"], "r": v["score"]["r"]}),
        ))
    });
    let day = crate::day_trade::route(State(state.clone()))
        .await
        .ok()
        .map(|j| j.0);
    Json(json!({
        "warning": crate::intraday::SEBI,
        "intraday": {
            "at": intraday.at, "live": intraday.markets, "last_session": intraday_last,
            "record": so_far,
            "study": serde_json::from_str::<Value>(include_str!("intraday.json")).unwrap_or_default(),
        },
        "structure": {
            "at": structure.at, "live": structure.markets, "last_session": structure_last,
            "record": crate::structure::record(&state),
            "study": serde_json::from_str::<Value>(include_str!("structure.json")).unwrap_or_default(),
        },
        "daily_target": serde_json::from_str::<Value>(include_str!("daily_target.json")).unwrap_or_default(),
        "indicators": {
            "study": serde_json::from_str::<Value>(include_str!("indicators.json")).unwrap_or_default(),
        },
        "day_trade": day,
    }))
}
