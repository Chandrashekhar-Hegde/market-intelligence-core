//! `GET /api/v1/setup?symbol=…&capital=…[&risk=…][&target=…][&stop=…]`: the partner's 5-Star
//! Setup checklist on one instrument today, the size its stop allows, the odds with no edge, and
//! the setup's tested record on NSE (#230). The checklist and the trade maths are
//! `gm_domain::analysis::{setup, sizing}`; the record is `five_star.json` (bin/five_star.rs).
use axum::{
    Json,
    extract::{Query, State},
};
use gm_domain::analysis::{
    setup::{self, COST, MAX_STOP, Ohlcv},
    sizing,
};
use gm_domain::indicators::ema_series;
use gm_integrations::markets;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{ApiError, AppState};

const RECORD: &str = include_str!("five_star.json");
/// Two years of days: the 200-day trend plus a 170-session base, with room.
const RANGE: &str = "2y";
/// Trades whose chance of a 10% fall of the account is worked out.
const NEXT_TRADES: usize = 50;
/// The book's default target: 1:3.
const DEFAULT_TARGET: f64 = 3.0;

#[derive(Deserialize)]
pub struct SetupQuery {
    symbol: String,
    capital: f64,
    /// Share of capital to risk; the book's rule when absent.
    risk: Option<f64>,
    /// Target as a multiple of the risk.
    target: Option<f64>,
    /// Your own stop; the right side's low when absent.
    stop: Option<f64>,
}

pub async fn setup(
    State(state): State<AppState>,
    Query(q): Query<SetupQuery>,
) -> Result<Json<Value>, ApiError> {
    if !q.capital.is_finite()
        || q.capital <= 0.0
        || q.risk
            .is_some_and(|r| !(0.0..=0.05).contains(&r) || r == 0.0)
    {
        return Err(ApiError::bad_request(
            "capital must be positive and risk between 0 and 5% (0.05)",
        ));
    }
    let target = q.target.unwrap_or(DEFAULT_TARGET);
    if !(0.5..=20.0).contains(&target) {
        return Err(ApiError::bad_request(
            "target must be between 0.5 and 20 times the risk",
        ));
    }
    let chart = state
        .yahoo
        .chart(&q.symbol, RANGE)
        .await
        .map_err(ApiError::provider)?;
    let bars: Vec<Ohlcv> = chart
        .bars
        .iter()
        .map(|b| Ohlcv {
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: b.volume as f64,
        })
        .collect();
    let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let t = bars
        .len()
        .checked_sub(1)
        .ok_or_else(|| ApiError::bad_request("no price history"))?;
    let check = setup::check(
        &bars,
        &ema_series(&closes, setup::TREND_FAST),
        &ema_series(&closes, setup::TREND_SLOW),
        t,
    );
    let entry = chart.meta.last_price.unwrap_or(closes[t]);

    // The market filter: the home index against its 10-day EMA (the book reads NIFTY).
    let meta = &chart.meta;
    let market = match markets::default_benchmark(
        &meta.symbol,
        meta.instrument_type.as_deref(),
        meta.currency.as_deref(),
    ) {
        Some((index, name)) => match state.yahoo.chart(index, "6mo").await {
            Ok(c) => {
                let cl: Vec<f64> = c.bars.iter().map(|b| b.close).collect();
                let ema = ema_series(&cl, 10);
                cl.last()
                    .zip(ema.last())
                    .filter(|(_, e)| e.is_finite())
                    .map(|(c, e)| json!({ "index": name, "above_10ema": c > e }))
            }
            Err(_) => None,
        },
        None => None,
    };
    let above = market.as_ref().is_none_or(|m| m["above_10ema"] == true);

    let (stop, stop_from) = match (q.stop, &check) {
        (Some(s), _) => (s, "yours"),
        (None, Some(c)) if c.stop >= entry * (1.0 - MAX_STOP) && c.stop < entry => {
            (c.stop, "the right side's low")
        }
        _ => (
            entry * (1.0 - MAX_STOP),
            "the book's widest stop, 4% under the price",
        ),
    };
    let risk = q.risk.unwrap_or_else(|| sizing::book_risk(above, 0));
    let position = sizing::position(q.capital, risk, entry, stop, COST);
    // What the order does to the price (square-root law, 0.19): the last year's daily swing and
    // median traded value.
    let year = &bars[bars.len().saturating_sub(250)..];
    let r: Vec<f64> = year
        .windows(2)
        .map(|w| (w[1].close / w[0].close).ln())
        .collect();
    let m = r.iter().sum::<f64>() / r.len().max(1) as f64;
    let sd = (r.iter().map(|x| (x - m).powi(2)).sum::<f64>() / r.len().max(2) as f64).sqrt();
    let mut v: Vec<f64> = year.iter().map(|b| b.close * b.volume).collect();
    v.sort_by(f64::total_cmp);
    let impact = position
        .as_ref()
        .and_then(|p| gm_domain::analysis::impact::impact(p.notional, v[v.len() / 2], sd));

    // The tested record: the study's row for this market filter and the nearest fixed target.
    let record: Value = serde_json::from_str(RECORD).unwrap_or(Value::Null);
    let filter = if above {
        "NIFTY above its 10 EMA"
    } else {
        "none"
    };
    let rows = record["rows"].as_array().cloned().unwrap_or_default();
    let nearest = rows
        .iter()
        .filter(|r| r["filter"] == filter)
        .filter_map(|r| {
            Some((
                r,
                r["exit"]
                    .as_str()?
                    .strip_prefix("1:")?
                    .parse::<f64>()
                    .ok()?,
            ))
        })
        .min_by(|a, b| (a.1 - target).abs().total_cmp(&(b.1 - target).abs()))
        .map(|(r, _)| r.clone());
    let win = nearest
        .as_ref()
        .and_then(|r| r["win_rate"].as_f64())
        .unwrap_or(setup::no_edge_win(target));
    Ok(Json(json!({
        "symbol": meta.symbol,
        "price": entry,
        "check": check,
        "market": market,
        "stop": stop,
        "stop_from": stop_from,
        "target": entry + target * (entry - stop),
        "target_r": target,
        "risk": risk,
        "risk_from": if q.risk.is_some() { "yours" } else if above { "the book's normal 0.6%" } else { "the book's 0.25% when the market is under its 10-day EMA" },
        "position": position,
        "impact": impact,
        "no_edge_win": setup::no_edge_win(target),
        "breakeven_win": setup::breakeven_win(target, COST / ((entry - stop) / entry).max(1e-9)),
        "record": nearest,
        "record_book_exit": rows.iter().find(|r| r["filter"] == filter && r["exit"] == "book"),
        "record_summary": { "breakouts": record["breakouts"], "passing": record["passing"], "first": record["days"]["first"], "last": record["days"]["last"] },
        "kelly": sizing::kelly(win, target),
        "chance_of_10pct_fall": sizing::chance_of_fall(win, target, risk, NEXT_TRADES, 42),
        "next_trades": NEXT_TRADES,
        "verdict": "No call: on NSE since 2016 this setup didn't beat random stocks bought the same day with the same stop by more than chance.",
    })))
}
