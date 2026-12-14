//! The lean's live record (0.32). Before this, the app's main advice (Buy now / Wait / Avoid)
//! rested only on the 2016–26 test (`bin/lean_study`); day trades, intraday signals and news
//! hold-backs were recorded, the lean was not.
//! - **Recording:** once per NSE day, after the daily files are read, every liquid share's lean
//!   (₹1 crore traded on a typical day, ETFs left out, as in the study) goes to `leans.jsonl`.
//! - **Scoring:** a day's leans are scored once 21 sessions have passed: each group's month
//!   against the average recorded share that day, from the same NSE files. That is the study's
//!   own measure, so the live record and the test can be read side by side.
use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use serde_json::{Value, json};

use crate::AppState;
use crate::exchange::{Store, closes_of};
use gm_domain::analysis::{lean, screen::Screened};

const FILE: &str = "leans.jsonl";
/// The study's bar for a liquid share: ₹1 crore traded on a typical day.
const MIN_VALUE: f64 = 1e7;

/// Appends the newest NSE day's leans, once per day.
pub fn record(state: &AppState, store: &Store, screened: &[Screened]) {
    let (Some(dir), Some(day)) = (&state.data_dir, store.days.last()) else {
        return;
    };
    let path = dir.join(FILE);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let last = text
        .lines()
        .last()
        .and_then(|l| serde_json::from_str::<Value>(l).ok());
    if last.is_some_and(|v| v["date"] == day.to_string()) {
        return;
    }
    let leans: BTreeMap<&str, lean::Action> = screened
        .iter()
        .filter(|s| !s.etf && s.median_value >= MIN_VALUE)
        .filter_map(|s| Some((s.symbol.as_str(), s.lean?)))
        .collect();
    if leans.is_empty() {
        return;
    }
    use std::io::Write as _;
    let line = json!({"date": day, "leans": leans}).to_string() + "\n";
    let wrote = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| f.write_all(line.as_bytes()));
    if let Err(error) = wrote {
        tracing::warn!(%error, "the day's leans were not recorded");
    }
}

/// The record so far, from the recorded days and the store's prices.
pub fn score(state: &AppState) -> Value {
    let Some(dir) = &state.data_dir else {
        return Value::Null;
    };
    let text = std::fs::read_to_string(dir.join(FILE)).unwrap_or_default();
    let guard = state.exchange.read().expect("exchange lock");
    score_text(&text, &guard.0)
}

fn score_text(text: &str, store: &Store) -> Value {
    let index: HashMap<NaiveDate, usize> = store
        .days
        .iter()
        .enumerate()
        .map(|(i, d)| (*d, i))
        .collect();
    let last = store.days.len().saturating_sub(1);
    let mut closes: HashMap<&str, Vec<f64>> = HashMap::new();
    let mut groups: BTreeMap<&'static str, (Vec<f64>, usize)> = BTreeMap::new();
    let (mut first, mut pending, mut scored) = (None::<String>, 0usize, 0usize);
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(date) = v["date"].as_str().and_then(|d| d.parse::<NaiveDate>().ok()) else {
            continue;
        };
        first.get_or_insert_with(|| date.to_string());
        let Some(&d) = index.get(&date) else { continue };
        if d + lean::HORIZON > last {
            pending += 1;
            continue;
        }
        // Each recorded share's month after the day, by its lean.
        let mut rets: Vec<(&'static str, f64)> = Vec::new();
        for (sym, action) in v["leans"].as_object().into_iter().flatten() {
            let Some((key, pts)) = store.series.get_key_value(sym.as_str()) else {
                continue;
            };
            let c = closes.entry(key.as_str()).or_insert_with(|| closes_of(pts));
            let at = |day: usize| pts.iter().rposition(|p| p.0 as usize <= day);
            let (Some(i), Some(j)) = (at(d), at(d + lean::HORIZON)) else {
                continue;
            };
            if pts[i].0 as usize != d || c[i].is_nan() || c[i] <= 0.0 || !c[j].is_finite() {
                continue;
            }
            let group = match action.as_str() {
                Some("buy_now") => "buy_now",
                Some("avoid") => "avoid",
                _ => "wait",
            };
            rets.push((group, c[j] / c[i] - 1.0));
        }
        if rets.len() < 20 {
            continue;
        }
        let average = rets.iter().map(|r| r.1).sum::<f64>() / rets.len() as f64;
        for g in ["buy_now", "wait", "avoid"] {
            let mine: Vec<f64> = rets.iter().filter(|r| r.0 == g).map(|r| r.1).collect();
            if mine.is_empty() {
                continue;
            }
            let e = groups.entry(g).or_default();
            e.0.push(mine.iter().sum::<f64>() / mine.len() as f64 - average);
            e.1 += mine.len();
        }
        scored += 1;
    }
    let groups: BTreeMap<&str, Value> = groups
        .into_iter()
        .map(|(g, (days, shares))| {
            let mean = days.iter().sum::<f64>() / days.len().max(1) as f64;
            (
                g,
                json!({"days": days.len(), "share_days": shares, "against_average": mean}),
            )
        })
        .collect();
    json!({
        "since": first,
        "days_scored": scored,
        "days_waiting": pending,
        "groups": groups,
        "test": {"buy_now": lean::BUY_NOW_EDGE.0, "avoid": lean::AVOID_EDGE.0},
        "note": "Each day's leans, a month (21 sessions) on, against the average recorded share that day, from NSE's daily files. Days overlap, so read it as a running average, not a test.",
    })
}

#[cfg(test)]
mod tests {
    use crate::exchange::{Point, Store};

    /// Three days; 25 shares that rise 1% a session and 25 that fall 1%: a month later, the
    /// risers (recorded Buy now) beat the average by the gap, the fallers (Avoid) trail it.
    #[test]
    fn a_recorded_day_is_scored_after_a_month_against_the_average_share() {
        let n = 30;
        let mut store = Store {
            days: (0..n)
                .map(|k| {
                    chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()
                        + chrono::Days::new(k as u64)
                })
                .collect(),
            ..Store::default()
        };
        let mut leans = serde_json::Map::new();
        for s in 0..50 {
            let up = s < 25;
            let r: f32 = if up {
                0.01f32.ln_1p()
            } else {
                (-0.01f32).ln_1p()
            };
            let mut close = 100.0f32;
            let pts = (0..n as u32)
                .map(|k| {
                    if k > 0 {
                        close *= r.exp();
                    }
                    Point(k, close, if k > 0 { r } else { 0.0 }, 2e7)
                })
                .collect();
            store.series.insert(format!("S{s}"), pts);
            leans.insert(format!("S{s}"), if up { "buy_now" } else { "avoid" }.into());
        }
        let day = |k: u64| {
            (chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap() + chrono::Days::new(k))
                .to_string()
        };
        let text = [
            serde_json::json!({"date": day(0), "leans": leans}).to_string(),
            serde_json::json!({"date": day(20), "leans": leans}).to_string(),
        ]
        .join("\n");
        let v = super::score_text(&text, &store);
        // Day 0 is scored (day 21 exists); day 20 waits for day 41.
        assert_eq!(
            (v["days_scored"].as_u64(), v["days_waiting"].as_u64()),
            (Some(1), Some(1))
        );
        let (up, down) = (1.01f64.powi(21) - 1.0, 0.99f64.powi(21) - 1.0);
        let avg = (up + down) / 2.0;
        let b = v["groups"]["buy_now"]["against_average"].as_f64().unwrap();
        let a = v["groups"]["avoid"]["against_average"].as_f64().unwrap();
        assert!((b - (up - avg)).abs() < 1e-4, "{v}");
        assert!((a - (down - avg)).abs() < 1e-4, "{v}");
        assert_eq!(v["groups"]["buy_now"]["share_days"], 25);
        assert_eq!(v["since"], day(0));
    }
}
