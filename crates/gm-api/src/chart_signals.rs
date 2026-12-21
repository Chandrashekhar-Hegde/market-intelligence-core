//! `GET /api/v1/chart_signals?symbol=` (0.26): the common chart signals on this share in the last
//! week, each with what it did across NSE (`bin/chart_vs_maths`), beside the maths.
use axum::{
    Json,
    extract::{Query, State},
};
use gm_domain::indicators::{CHART_SIGNALS, chart_signals};

use crate::{ApiError, AppState};

/// The study: every signal's record on NSE, 2015–2026.
const STUDY: &str = include_str!("chart_vs_maths.json");
/// Signals this many sessions old or newer are shown.
const RECENT: usize = 5;

#[derive(serde::Deserialize)]
pub struct Q {
    symbol: String,
}

/// What a signal did on NSE over a month (21 sessions), in a sentence.
pub fn verdict(rec: &serde_json::Value) -> String {
    let m = rec["holds"]
        .as_array()
        .and_then(|h| h.iter().find(|x| x["hold"] == 21))
        .cloned()
        .unwrap_or_default();
    let edge = m["edge"].as_f64().unwrap_or(0.0) * 100.0;
    let side = rec["side"].as_i64().unwrap_or(1);
    let compare = |e: f64| {
        format!(
            "{:.2}% {} the average share",
            e.abs(),
            if e >= 0.0 { "more than" } else { "less than" }
        )
    };
    if m["passes"] == true {
        format!(
            "holds up on NSE: shares then made {} over a month, in both halves of the decade.",
            compare(edge)
        )
    } else if m["backwards"] == true {
        format!(
            "works the other way on NSE: read as a {}, yet shares then made {} over a month.",
            if side > 0 { "buy" } else { "sell" },
            compare(edge)
        )
    } else {
        format!(
            "no edge on NSE: shares then made {} over a month, within chance.",
            compare(edge)
        )
    }
}

pub async fn route(
    State(state): State<AppState>,
    Query(q): Query<Q>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let study: serde_json::Value = serde_json::from_str(STUDY).expect("chart_vs_maths.json");
    let chart = state
        .yahoo
        .chart(&q.symbol, "2y")
        .await
        .map_err(ApiError::provider)?;
    // Adjusted for splits; the day's high and low scaled the same way.
    let scale: Vec<f64> = chart
        .bars
        .iter()
        .map(|b| b.adjusted_close() / b.close)
        .collect();
    let close: Vec<f64> = chart.bars.iter().map(|b| b.adjusted_close()).collect();
    let high: Vec<f64> = chart
        .bars
        .iter()
        .zip(&scale)
        .map(|(b, s)| b.high * s)
        .collect();
    let low: Vec<f64> = chart
        .bars
        .iter()
        .zip(&scale)
        .map(|(b, s)| b.low * s)
        .collect();
    let volume: Vec<f64> = chart.bars.iter().map(|b| b.volume as f64).collect();
    let n = close.len();
    let records = study["signals"].as_array().cloned().unwrap_or_default();
    let record = |id: &str| {
        records
            .iter()
            .find(|r| r["id"] == id)
            .cloned()
            .unwrap_or_default()
    };
    let signals: Vec<serde_json::Value> = chart_signals(&close, &high, &low, &volume)
        .into_iter()
        .filter(|(i, _)| i + RECENT >= n)
        .rev()
        // Each signal once, at its latest.
        .scan(std::collections::HashSet::new(), |seen, (i, k)| {
            Some(seen.insert(k).then_some((i, k)))
        })
        .flatten()
        .map(|(i, k)| {
            let (id, words, side) = CHART_SIGNALS[k];
            let rec = record(id);
            let age = n - 1 - i;
            let when = match age {
                0 => "today".to_string(),
                1 => "yesterday".to_string(),
                a => format!("{a} sessions ago"),
            };
            serde_json::json!({
                "id": id, "side": side, "age": age,
                "line": format!("{words} ({when}): {}", verdict(&rec)),
                "record": rec,
            })
        })
        .collect();
    // The maths beside them: 12-1 momentum, and the best chart buy signal's monthly edge.
    let edge21 = |r: &serde_json::Value| {
        r["holds"]
            .as_array()
            .and_then(|h| h.iter().find(|x| x["hold"] == 21))
            .and_then(|x| x["edge"].as_f64())
    };
    let maths = record("momentum_top10");
    let best_chart = records
        .iter()
        .filter(|r| r["side"] == 1 && r["id"] != "momentum_top10")
        .filter_map(|r| Some((r["words"].as_str()?.to_string(), edge21(r)?)))
        .max_by(|a, b| a.1.total_cmp(&b.1));
    // A year ago to a month ago, as the lean measures momentum.
    let (year, month) = (
        gm_domain::analysis::lean::MOMENTUM_DAYS,
        gm_domain::analysis::lean::SKIP_DAYS,
    );
    let rise = (n > year).then(|| close[n - 1 - month] / close[n - 1 - year] - 1.0);
    // Read from the study, so the sentence follows whatever it found.
    let passes = |r: &serde_json::Value| {
        r["holds"]
            .as_array()
            .is_some_and(|h| h.iter().any(|x| x["hold"] == 21 && x["passes"] == true))
    };
    let warnings: Vec<String> = records
        .iter()
        .filter(|r| {
            r["side"] == -1
                && r["holds"]
                    .as_array()
                    .is_some_and(|h| h.iter().any(|x| x["passes"] == true))
        })
        .filter_map(|r| r["words"].as_str().map(|w| w.to_lowercase()))
        .collect();
    let which = match (edge21(&maths), &best_chart) {
        (Some(m), Some((w, c))) => format!(
            "Which has been more accurate on NSE: the maths. The 10% of shares that rose most over the year to a month ago made {:.2}% more than the average share over a month{}; the best chart buy signal ({}) made {:+.2}%{}.{}",
            m * 100.0,
            if passes(&maths) {
                ", and it passed the test"
            } else {
                ""
            },
            w.to_lowercase(),
            c * 100.0,
            if records
                .iter()
                .any(|r| r["side"] == 1 && r["id"] != "momentum_top10" && passes(r))
            {
                ""
            } else {
                ", and no chart buy signal passed"
            },
            if warnings.is_empty() {
                String::new()
            } else {
                format!(
                    " Chart signals that held up as warnings: {}.",
                    warnings.join("; ")
                )
            }
        ),
        _ => "The study is missing.".to_string(),
    };
    Ok(Json(serde_json::json!({
        "symbol": q.symbol,
        "signals": signals,
        "none": signals.is_empty().then_some("No common chart signal in the last 5 sessions."),
        "rise_12_1": rise,
        "maths": rise.map(|r| format!("The maths on this share: it {} {:.0}% over the year to a month ago; the rule buys the 10% of NSE shares that rose most.", if r >= 0.0 { "rose" } else { "fell" }, r.abs() * 100.0)),
        "which": which,
        "study": {"from": study["from"], "to": study["to"], "bar_t": study["bar_t"], "tests": study["tests"]},
    })))
}

#[cfg(test)]
mod tests {
    #[test]
    fn verdicts_say_which_way_a_signal_held() {
        let rec = |passes: bool, backwards: bool, edge: f64, side: i8| serde_json::json!({"side": side, "holds": [{"hold": 21, "edge": edge, "passes": passes, "backwards": backwards}]});
        assert_eq!(
            super::verdict(&rec(true, false, -0.0042, -1)),
            "holds up on NSE: shares then made 0.42% less than the average share over a month, in both halves of the decade."
        );
        assert!(
            super::verdict(&rec(false, true, -0.0085, 1))
                .starts_with("works the other way on NSE: read as a buy")
        );
        assert!(
            super::verdict(&rec(false, false, 0.0005, 1))
                .starts_with("no edge on NSE: shares then made 0.05% more")
        );
        // The shipped study parses and has every signal plus the maths.
        let s: serde_json::Value = serde_json::from_str(super::STUDY).unwrap();
        assert_eq!(
            s["signals"].as_array().unwrap().len(),
            gm_domain::indicators::CHART_SIGNALS.len() + 1
        );
    }
}
