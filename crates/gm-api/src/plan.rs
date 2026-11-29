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
const HISTORY: usize = 500;
/// The growth every market holding is given: NIFTY 50's average over ten years to Nov 2026
/// (11.5% a year, ± about 5%, the app's own analysis). Each holding keeps its own swings and
/// co-movements, but not its recent average: one company's or one asset's past growth can't be
/// told apart from the market's (Phase 0.9), and the momentum stocks were chosen *because* their
/// past year was large, so replaying it would promise what selection put there.
const EQUITY_GROWTH: f64 = 0.115;

#[derive(Debug, Deserialize)]
pub struct PlanQuery {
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

pub async fn plan_route(
    State(state): State<AppState>,
    Query(q): Query<PlanQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if !(1_000.0..=1e9).contains(&q.amount) || !(1..=750).contains(&q.days) {
        return Err(ApiError::bad_request(
            "amount must be ₹1,000 to ₹100 crore and days 1 to 750".to_string(),
        ));
    }
    let max_loss = q.max_loss.unwrap_or(q.amount * 0.05).max(0.0);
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

    let (picks_all, momentum): (Vec<String>, Vec<String>) = {
        let guard = state.exchange.read().expect("exchange lock");
        let (store, screened) = &*guard;
        let mut add = |sym: &str, name: &str| -> Option<usize> {
            let points = store.series.get(sym)?;
            let last = points.last()?;
            if let Some(i) = holdings.iter().position(|h| h.symbol == sym) {
                return Some(i);
            }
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
        let mut mom: Vec<_> = screened
            .iter()
            .filter(|s| s.verdict == Verdict::Consider && !s.etf && s.momentum_12_1.is_some())
            .collect();
        mom.sort_by(|a, b| {
            b.momentum_12_1
                .unwrap_or(0.0)
                .total_cmp(&a.momentum_12_1.unwrap_or(0.0))
        });
        // As many as the amount carries: each stock costs a ₹15.93 DP charge to sell.
        let k = ((q.amount / 10_000.0) as usize).clamp(2, MOMENTUM_TOP.min(10));
        let momentum: Vec<String> = mom
            .iter()
            .take(k)
            .filter_map(|s| add(&s.symbol, &s.symbol).map(|_| s.symbol.clone()))
            .collect();
        let picks: Vec<String> = q
            .picks
            .as_deref()
            .unwrap_or("")
            .split(',')
            .map(|s| s.trim().trim_end_matches(".NS").to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            .take(10)
            .filter_map(|s| add(&s, &s).map(|_| s))
            .collect();
        (picks, momentum)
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
    if let (Some(n), Some(g)) = (idx("NIFTYBEES"), idx("GOLDBEES")) {
        specs.push(OptionSpec {
            name: "NIFTY and gold ETFs, equal risk".into(),
            weights: equal_risk(&[n, g]),
        });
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
    Ok(Json(serde_json::json!({
        "plan": result,
        "history_days": common.len(),
        "method": "10,000 futures per choice, drawn in week-long blocks from the same past days for every holding (so they move together as they did), each holding given the market's long-run growth (11.5% a year) rather than its own recent run, bought in whole units, with delivery costs (0.25%) and the DP charge (₹15.93) per holding sold; the overnight fund grows at its recent yield. The pick, among choices whose average loss in the worst 5% of futures stays within your limit: with a profit goal, the one most likely to end at or above it; otherwise the best typical result.",
    })))
}

fn covariance(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len()).max(2) as f64;
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - ma) * (y - mb))
        .sum::<f64>()
        / (n - 1.0)
}
