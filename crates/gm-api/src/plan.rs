//! `/api/v1/plan`: "₹X for N days, losing at most ₹L: how should I hold it?" Builds real
//! choices from the funds list (the best overnight fund) and the exchange store (NIFTY and gold
//! ETFs, the momentum lean, or the caller's own picks), aligns their daily returns, and runs the
//! planner (`gm_domain::analysis::planner`).

use axum::{
    Json,
    extract::{Query, State},
};
use gm_domain::analysis::{
    mix::erc_weights,
    planner::{Holding, OptionSpec, plan},
    screen::{MOMENTUM_TOP, Verdict},
};
use serde::Deserialize;

use crate::{ApiError, AppState};

/// Trading days of shared history the simulation draws from (about two years).
pub const HISTORY: usize = 500;
/// The growth every market holding is given: NIFTY 50's average over ten years to Nov 2026
/// (11.5% a year, ± about 5%, the app's own analysis). Each holding keeps its own swings and
/// co-movements, but not its recent average: one company's or one asset's past growth can't be
/// told apart from the market's (Phase 0.9), and the momentum stocks were chosen *because* their
/// past year was large, so replaying it would promise what selection put there.
pub const EQUITY_GROWTH: f64 = 0.115;
/// Single stocks are offered only for periods at least this long (about 6 months). No tested
/// method picks single stocks over days or weeks: every timing rule failed on the NIFTY 50
/// (0.6), and the momentum lean was tested on stocks held a month at a time for years.
pub const STOCKS_FROM_DAYS: usize = 126;
/// The per-stock DP charge on selling may take at most this share of the amount, which sets how
/// many stocks an amount can hold.
pub const MAX_CHARGE_SHARE: f64 = 0.005;
/// A pick must have traded in the last this many sessions of the store (the screen's own rule).
pub const TRADED_WITHIN: u32 = 5;

/// The day to have sold by: `days` weekdays from the session after `last` (the close the prices
/// come from). Exchange holidays aren't known here, so it is "about".
pub fn sell_by(last: chrono::NaiveDate, days: usize) -> chrono::NaiveDate {
    use chrono::Datelike as _;
    let mut d = last;
    let mut n = 0;
    while n < days {
        d = d.succ_opt().expect("date");
        if d.weekday().num_days_from_monday() < 5 {
            n += 1;
        }
    }
    d
}

/// How many stocks the amount carries: each one sold costs a DP charge (₹15.93), kept within
/// `MAX_CHARGE_SHARE` of the amount, between 2 and 10.
pub fn stocks_for(amount: f64) -> usize {
    ((amount * MAX_CHARGE_SHARE / gm_domain::analysis::plain::DP_CHARGE).floor() as usize)
        .clamp(2, 10)
}

/// Why these choices for this period and amount, in one line.
pub fn choices_why(days: usize, amount: f64) -> String {
    if days < STOCKS_FROM_DAYS {
        format!(
            "For {days} trading days the choices are the cash-like fund, the NIFTY 50 ETF, gold, silver, and these at equal risk: no tested method picks single stocks over days or weeks, so none are offered unless you name them."
        )
    } else {
        format!(
            "For {days} trading days the choices add the momentum lean ({} stocks: each costs ₹15.93 to sell, so ₹{:.0} carries {} within 0.5% in charges). Over long periods index funds and ETFs stay the evidence-based default.",
            stocks_for(amount),
            amount,
            stocks_for(amount)
        )
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct PlanQuery {
    amount: f64,
    /// Trading days to hold (1 … 750).
    days: usize,
    /// The most you can stand to lose, ₹ (default 5% of the amount).
    max_loss: Option<f64>,
    /// Your own NSE symbols, comma-separated (e.g. RELIANCE,ITC).
    picks: Option<String>,
    /// The profit you want, ₹ after costs: the pick is then the choice most likely to reach it.
    goal: Option<f64>,
}

pub(crate) async fn plan_route(
    State(state): State<AppState>,
    Query(q): Query<PlanQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if !(1_000.0..=1e9).contains(&q.amount) || !(1..=750).contains(&q.days) {
        return Err(ApiError::bad_request(
            "amount must be ₹1,000 to ₹100 crore and days 1 to 750".to_string(),
        ));
    }
    let max_loss = q.max_loss.unwrap_or(q.amount * 0.05).max(0.0);
    // Today's leans with news (0.22): momentum shares must lean Buy now; every share's is shown.
    let news = crate::news_move::nse_overlay(&state).await;
    let mut leans = serde_json::Map::new();
    let mut holdings: Vec<Holding> = Vec::new();
    let mut series: Vec<Option<Vec<(u32, f64)>>> = Vec::new();

    // The cash-like choice: the overnight fund with the best 3-month return (no exit load).
    {
        let funds = state.funds.read().expect("funds lock");
        let best = funds
            .items
            .iter()
            .filter(|f| {
                f.category.to_ascii_lowercase().contains("overnight") && f.return_3m.is_some()
            })
            .max_by(|a, b| {
                a.return_3m
                    .unwrap_or(0.0)
                    .total_cmp(&b.return_3m.unwrap_or(0.0))
            });
        let Some(f) = best else {
            return Err(ApiError::bad_request(
                "the fund list is still loading; try again in a minute".to_string(),
            ));
        };
        holdings.push(Holding {
            symbol: format!("AMFI:{}", f.code),
            name: f.name.clone(),
            price: f.nav,
            cash_yield: Some((1.0 + f.return_3m.unwrap_or(0.0)).powf(4.0) - 1.0),
        });
        series.push(None);
    }

    let mut liquidity: std::collections::HashMap<String, (f64, f64)> =
        std::collections::HashMap::new();
    let (picks_all, momentum, skipped, last_day): (
        Vec<String>,
        Vec<String>,
        Vec<serde_json::Value>,
        Option<chrono::NaiveDate>,
    ) = {
        let guard = state.exchange.read().expect("exchange lock");
        let (store, screened) = &*guard;
        let last_idx = store.days.len().saturating_sub(1) as u32;
        let mut add = |sym: &str, name: &str| -> Option<usize> {
            let points = store.series.get(sym)?;
            let last = points.last()?;
            if let Some(i) = holdings.iter().position(|h| h.symbol == sym) {
                return Some(i);
            }
            // The last year's daily swing and median traded value, for the order's impact.
            let year = &points[points.len().saturating_sub(250)..];
            let r: Vec<f64> = year.iter().map(|p| p.2 as f64).collect();
            let m = r.iter().sum::<f64>() / r.len().max(1) as f64;
            let sd =
                (r.iter().map(|x| (x - m).powi(2)).sum::<f64>() / r.len().max(2) as f64).sqrt();
            let mut v: Vec<f64> = year.iter().map(|p| p.3 as f64).collect();
            v.sort_by(f64::total_cmp);
            liquidity.insert(sym.to_string(), (sd, v[v.len() / 2]));
            holdings.push(Holding {
                symbol: sym.to_string(),
                name: name.to_string(),
                price: last.1 as f64,
                cash_yield: None,
            });
            series.push(Some(points.iter().map(|p| (p.0, p.2 as f64)).collect()));
            Some(holdings.len() - 1)
        };
        add("NIFTYBEES", "NIFTY 50 ETF (NIFTYBEES)");
        add("GOLDBEES", "Gold ETF (GOLDBEES)");
        add("SILVERBEES", "Silver ETF (SILVERBEES)");
        let mut mom: Vec<_> = screened
            .iter()
            .filter(|s| s.verdict == Verdict::Consider && !s.etf && s.momentum_12_1.is_some())
            .collect();
        mom.sort_by(|a, b| {
            b.momentum_12_1
                .unwrap_or(0.0)
                .total_cmp(&a.momentum_12_1.unwrap_or(0.0))
        });
        // Only for long enough periods, and as many as the amount carries.
        let k = if q.days >= STOCKS_FROM_DAYS {
            stocks_for(q.amount).min(MOMENTUM_TOP)
        } else {
            0
        };
        let buy_now = serde_json::json!("buy_now");
        let momentum: Vec<String> = mom
            .iter()
            .filter(|s| {
                store.series.get(&s.symbol).is_some_and(|p| {
                    crate::exchange::lean_now(p, news.get(&s.symbol), None)["action"] == buy_now
                })
            })
            .take(k)
            .filter_map(|s| add(&s.symbol, &s.symbol).map(|_| s.symbol.clone()))
            .collect();
        // A pick must still trade: a renamed or delisted listing keeps its old days in the
        // store, and would both price the order at an old close and cut the shared history.
        let mut skipped = Vec::new();
        let mut picks: Vec<String> = Vec::new();
        for sym in q
            .picks
            .as_deref()
            .unwrap_or("")
            .split(',')
            .map(|s| s.trim().trim_end_matches(".NS").to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            .take(10)
        {
            match store.series.get(&sym).and_then(|p| p.last()) {
                None => skipped.push(serde_json::json!({"symbol": sym, "why": "not an NSE share or ETF"})),
                Some(last) if last.0 + TRADED_WITHIN <= last_idx => skipped.push(serde_json::json!({
                    "symbol": sym,
                    "why": format!(
                        "no longer trades on NSE: its last day was {} (renamed, merged or delisted)",
                        store.days.get(last.0 as usize).map_or(String::new(), |d| d.format("%-d %b %Y").to_string())
                    ),
                })),
                Some(_) => {
                    if add(&sym, &sym).is_some() {
                        picks.push(sym);
                    }
                }
            }
        }
        for h in &holdings {
            if let Some(p) = store.series.get(&h.symbol) {
                leans.insert(
                    h.symbol.clone(),
                    crate::exchange::lean_now(p, news.get(&h.symbol), store.days.last().copied()),
                );
            }
        }
        (picks, momentum, skipped, store.days.last().copied())
    };

    // Daily returns on the days every traded holding has, the last HISTORY of them.
    let traded: Vec<usize> = (0..holdings.len())
        .filter(|&i| series[i].is_some())
        .collect();
    if traded.is_empty() {
        return Err(ApiError::bad_request(
            "the exchange data is still loading; try again in a few minutes".to_string(),
        ));
    }
    let mut common: Vec<u32> = series[traded[0]]
        .as_ref()
        .expect("traded")
        .iter()
        .map(|p| p.0)
        .collect();
    for &i in &traded[1..] {
        let days: std::collections::HashSet<u32> = series[i]
            .as_ref()
            .expect("traded")
            .iter()
            .map(|p| p.0)
            .collect();
        common.retain(|d| days.contains(d));
    }
    let common: Vec<u32> = common[common.len().saturating_sub(HISTORY)..].to_vec();
    if common.len() < 60 {
        return Err(ApiError::bad_request(format!(
            "only {} shared trading days; the planner needs 60",
            common.len()
        )));
    }
    let returns: Vec<Vec<f64>> = series
        .iter()
        .map(|s| match s {
            None => Vec::new(),
            Some(points) => {
                let by_day: std::collections::HashMap<u32, f64> = points.iter().copied().collect();
                let r: Vec<f64> = common
                    .iter()
                    .map(|d| by_day.get(d).copied().unwrap_or(0.0).clamp(-0.69, 0.69))
                    .collect();
                let mean = r.iter().sum::<f64>() / r.len().max(1) as f64;
                let drift = EQUITY_GROWTH.ln_1p() / 250.0;
                r.iter().map(|x| x - mean + drift).collect()
            }
        })
        .collect();

    let idx = |sym: &str| holdings.iter().position(|h| h.symbol == sym);
    let mut specs = vec![OptionSpec {
        name: format!("Park it in {}", holdings[0].name),
        weights: vec![(0, 1.0)],
    }];
    if let Some(n) = idx("NIFTYBEES") {
        specs.push(OptionSpec {
            name: "All in the NIFTY 50 ETF".into(),
            weights: vec![(n, 1.0)],
        });
    }
    if let Some(g) = idx("GOLDBEES") {
        specs.push(OptionSpec {
            name: "All in the gold ETF".into(),
            weights: vec![(g, 1.0)],
        });
    }
    let equal_risk = |ids: &[usize]| -> Vec<(usize, f64)> {
        let cov: Vec<Vec<f64>> = ids
            .iter()
            .map(|&a| {
                ids.iter()
                    .map(|&b| covariance(&returns[a], &returns[b]))
                    .collect()
            })
            .collect();
        ids.iter().copied().zip(erc_weights(&cov)).collect()
    };
    if let Some(s) = idx("SILVERBEES") {
        specs.push(OptionSpec {
            name: "All in the silver ETF".into(),
            weights: vec![(s, 1.0)],
        });
    }
    if let (Some(n), Some(g)) = (idx("NIFTYBEES"), idx("GOLDBEES")) {
        specs.push(OptionSpec {
            name: "NIFTY and gold ETFs, equal risk".into(),
            weights: equal_risk(&[n, g]),
        });
        if let Some(s) = idx("SILVERBEES") {
            specs.push(OptionSpec {
                name: "NIFTY, gold and silver ETFs, equal risk".into(),
                weights: equal_risk(&[n, g, s]),
            });
        }
    }
    let mom_ids: Vec<usize> = momentum.iter().filter_map(|s| idx(s)).collect();
    if mom_ids.len() >= 2 {
        let w = 1.0 / mom_ids.len() as f64;
        specs.push(OptionSpec {
            name: format!(
                "Momentum lean: {} stocks equally (not proven: 63% chance it is real)",
                mom_ids.len()
            ),
            weights: mom_ids.iter().map(|&i| (i, w)).collect(),
        });
    }
    let pick_ids: Vec<usize> = picks_all.iter().filter_map(|s| idx(s)).collect();
    if !pick_ids.is_empty() {
        specs.push(OptionSpec {
            name: format!("Your picks ({}), equal risk", picks_all.join(", ")),
            weights: equal_risk(&pick_ids),
        });
    }

    // A fresh draw for every new trading day, amount and period; the same answer within one.
    let seed = gm_domain::analysis::montecarlo::data_seed(
        &format!("plan|{}|{}", q.days, picks_all.join(",")),
        &common.last().copied().unwrap_or_default().to_string(),
        q.amount,
    );
    let goal = q.goal.filter(|g| *g > 0.0);
    let result = tokio::task::spawn_blocking(move || {
        plan(
            &holdings, &returns, &specs, q.amount, q.days, max_loss, goal, seed,
        )
    })
    .await
    .map_err(|e| ApiError::bad_request(format!("plan task failed: {e}")))?;
    // What each order does to its own price (square-root law).
    let mut result = result;
    for o in &mut result.options {
        for b in &mut o.bought {
            if let Some((sd, v)) = liquidity.get(&b.symbol) {
                b.impact = gm_domain::analysis::impact::impact(b.amount, *v, *sd);
            }
        }
    }
    Ok(Json(serde_json::json!({
        "plan": result,
        "history_days": common.len(),
        "track_record": track_record(q.days, max_loss / q.amount),
        "choices_why": choices_why(q.days, q.amount),
        "skipped_picks": skipped,
        "leans": leans,
        "prices_as_of": last_day,
        "sell_by": last_day.map(|d| sell_by(d, q.days)),
        "method": "10,000 futures per choice, drawn in week-long blocks from the same past days for every holding (so they move together as they did), each holding given the market's long-run growth (11.5% a year) rather than its own recent run, bought in whole units, with delivery costs (0.25%) and the DP charge (₹15.93) per holding sold; the overnight fund grows at its recent yield. Every share gets the same growth because no tested signal has shown one share beats another; today's leans and news decide which shares are offered (a momentum share must lean Buy now, with today's news applied) and are shown beside each, not the odds. A choice that breaks your limit when held to the end is tried with a stop-loss: each holding sold at the first day's close at or below the same share under its buy price (a gap past the stop taken in full), at the widest such stop that keeps the average of the worst 5% of futures within your limit. The pick, among choices within your limit: with a profit goal, the one most likely to end at or above it; otherwise the best typical result.",
    })))
}

pub fn covariance(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len()).max(2) as f64;
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - ma) * (y - mb))
        .sum::<f64>()
        / (n - 1.0)
}

/// The planner replayed at past month-ends without looking ahead (`bin/replay_plan`, #163).
const TRACK_RECORD: &str = include_str!("track_record.json");

/// The replay row nearest this request (period first, then loss limit as a share of the
/// amount), and one plain line about it.
pub fn track_record(days: usize, limit_share: f64) -> Option<serde_json::Value> {
    let all: serde_json::Value = serde_json::from_str(TRACK_RECORD).ok()?;
    let rows = all["rows"].as_array()?;
    let f = |r: &serde_json::Value, k: &str| r[k].as_f64().unwrap_or(f64::NAN);
    let row = rows.iter().min_by(|a, b| {
        let key = |r: &serde_json::Value| {
            (
                (f(r, "days") / days as f64).ln().abs(),
                (f(r, "limit") - limit_share).abs(),
            )
        };
        key(a)
            .partial_cmp(&key(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    })?;
    let pct = |x: f64| format!("{:+.1}%", x * 100.0);
    let share = |x: f64| format!("{:.0}%", x * 100.0);
    let beat = f(row, "mean") > f(row, "mean_third");
    let line = format!(
        "Track record: replayed at {} past month-ends since {} without looking ahead, for {} trading days with a {:.0}% loss limit, the pick made {} on average after costs, against {} for a third each in the cash fund, NIFTY and gold, and {} for the cash fund alone. It did at least as well as the third-each mix {} of the time and lost more than the limit {} of the time. {}",
        all["month_ends"],
        all["from"].as_str().unwrap_or(""),
        f(row, "days"),
        f(row, "limit") * 100.0,
        pct(f(row, "mean")),
        pct(f(row, "mean_third")),
        pct(f(row, "mean_cash")),
        share(f(row, "beat_third")),
        share(f(row, "breach")),
        if beat {
            "Here it has beaten the simple mix on average."
        } else {
            "Here it has not beaten the simple mix on average: keeping within the limit is what it does, not beating the market."
        }
    );
    let mut out = row.clone();
    out["line"] = serde_json::Value::String(line);
    Some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_sell_by_day_counts_weekdays_from_the_next_session() {
        let d = |y, m, day| chrono::NaiveDate::from_ymd_opt(y, m, day).unwrap();
        // Prices from Wednesday 2 Dec 2026: 3 days is Thu, Fri, Mon.
        assert_eq!(super::sell_by(d(2026, 12, 2), 3), d(2026, 12, 7));
        assert_eq!(super::sell_by(d(2026, 12, 4), 1), d(2026, 12, 7));
    }

    #[test]
    fn choices_follow_the_period_and_the_amount() {
        use super::{STOCKS_FROM_DAYS, choices_why, stocks_for};
        // ₹10,000 × 0.5% / ₹15.93 = 3 stocks; ₹1 lakh would carry 31, capped at 10; tiny amounts 2.
        assert_eq!(stocks_for(10_000.0), 3);
        assert_eq!(stocks_for(100_000.0), 10);
        assert_eq!(stocks_for(1_000.0), 2);
        assert!(choices_why(21, 10_000.0).contains("no tested method picks single stocks"));
        assert!(choices_why(STOCKS_FROM_DAYS, 10_000.0).contains("momentum lean (3 stocks"));
    }

    #[test]
    fn the_track_record_nearest_the_request_is_quoted_in_plain_words() {
        let r = super::track_record(63, 0.15).unwrap();
        assert_eq!(r["days"], 63);
        assert_eq!(r["limit"], 0.15);
        let line = r["line"].as_str().unwrap();
        assert!(line.starts_with("Track record: replayed at "), "{line}");
        assert!(
            line.contains("a third each in the cash fund, NIFTY and gold"),
            "{line}"
        );
        // A week with a 4% limit is nearest to 5 days and 5%.
        let w = super::track_record(6, 0.04).unwrap();
        assert_eq!(
            (w["days"].as_u64(), w["limit"].as_f64()),
            (Some(5), Some(0.05))
        );
    }
}
