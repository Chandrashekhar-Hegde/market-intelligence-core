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
    planner::{Holding, OptionSpec, Session, fan, plan, plan_intraday},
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
    /// Which kinds of choice to consider (0.23), comma-separated: cash, etfs, momentum,
    /// five_star, buy_now, picks. Without it: cash, ETFs, momentum (from 6 months) and picks.
    pools: Option<String>,
    /// Your own weights for your picks, e.g. RELIANCE:40,ITC:60 (0.23); equal risk without.
    weights: Option<String>,
    /// A day trade (0.23): bought at the open, sold by the close, on past sessions.
    #[serde(default)]
    intraday: bool,
}

/// The pools offered, with what each means.
pub const POOLS: [(&str, &str); 6] = [
    ("cash", "the overnight fund"),
    ("etfs", "the NIFTY 50, gold and silver ETFs"),
    (
        "momentum",
        "the shares that rose most in a year and lean Buy now",
    ),
    ("five_star", "shares passing the 5-Star check today"),
    ("buy_now", "the most traded NSE shares leaning Buy now"),
    ("picks", "your own picks"),
];

/// "RELIANCE:40,ITC:60" (or "RELIANCE 40") → symbol and weight; bad parts are skipped.
pub fn parse_weights(text: &str) -> std::collections::HashMap<String, f64> {
    text.split(',')
        .filter_map(|p| {
            let mut it = p.split([':', ' ', '=']).filter(|s| !s.is_empty());
            let sym = it
                .next()?
                .trim()
                .trim_end_matches(".NS")
                .to_ascii_uppercase();
            let w: f64 = it.next()?.trim().trim_end_matches('%').parse().ok()?;
            (w > 0.0).then_some((sym, w))
        })
        .collect()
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
    let pools: Option<Vec<String>> = q.pools.as_deref().map(|p| {
        p.split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect()
    });
    // Without a choice: cash, ETFs, momentum and picks (the 0.22 default); for a day trade,
    // the shares leaning Buy now and picks. Cash is always in: it is what the plan falls back to
    // when nothing else is within the limit.
    let wants = |pool: &str| {
        pool == "cash"
            || pools.as_ref().map_or(
                if q.intraday {
                    matches!(pool, "buy_now" | "picks")
                } else {
                    !matches!(pool, "five_star" | "buy_now")
                },
                |p| p.iter().any(|x| x == pool),
            )
    };
    // Today's leans with news (0.22): momentum shares must lean Buy now; every share's is shown.
    let news = crate::news_move::nse_overlay(&state).await;
    let mut leans = serde_json::Map::new();
    let mut holdings: Vec<Holding> = Vec::new();
    let mut series: Vec<Option<Vec<(u32, f64)>>> = Vec::new();

    // The cash-like choice (0.29): "an overnight fund", grown at the typical (median) overnight
    // fund's 3-month yield. They all lend for one day and earn almost the same, so naming the one
    // with the best last 3 months made an arbitrary fund house look like advice. Three examples
    // are named beside it; Explore → Park cash lists them all.
    let cash_funds = {
        let funds = state.funds.read().expect("funds lock");
        let mut overnight: Vec<&crate::funds::Fund> = funds
            .items
            .iter()
            .filter(|f| {
                f.category.to_ascii_lowercase().contains("overnight") && f.return_3m.is_some()
            })
            .collect();
        overnight.sort_by(|a, b| {
            b.return_3m
                .unwrap_or(0.0)
                .total_cmp(&a.return_3m.unwrap_or(0.0))
        });
        let Some(typical) = overnight.get(overnight.len() / 2) else {
            return Err(ApiError::bad_request(
                "the fund list is still loading; try again in a minute".to_string(),
            ));
        };
        let yearly = |f: &crate::funds::Fund| (1.0 + f.return_3m.unwrap_or(0.0)).powf(4.0) - 1.0;
        holdings.push(Holding {
            symbol: format!("AMFI:{}", typical.code),
            name: "an overnight fund".to_string(),
            price: typical.nav,
            cash_yield: Some(yearly(typical)),
        });
        series.push(None);
        serde_json::json!({
            "yearly": yearly(typical),
            "count": overnight.len(),
            "examples": overnight.iter().take(3).map(|f| serde_json::json!({"name": f.name, "yearly": yearly(f)})).collect::<Vec<_>>(),
            "words": format!(
                "Overnight funds lend for one day and earn almost the same: the typical one about {:.1}% a year now. For example {}. Explore → Park cash lists all {}.",
                yearly(typical) * 100.0,
                overnight.iter().take(3).map(|f| format!("{} ({:.1}%)", f.name, yearly(f) * 100.0)).collect::<Vec<_>>().join(", "),
                overnight.len()
            ),
        })
    };

    let mut liquidity: std::collections::HashMap<String, (f64, f64)> =
        std::collections::HashMap::new();
    #[allow(clippy::type_complexity)]
    let (picks_all, momentum, five_star, buy_now_list, skipped, last_day, session_maps): (
        Vec<String>,
        Vec<String>,
        Vec<String>,
        Vec<String>,
        Vec<serde_json::Value>,
        Option<chrono::NaiveDate>,
        Vec<std::collections::HashMap<u32, Session>>,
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
        // An ETF's official open is its pre-open auction price, and it is biased: NIFTYBEES lost
        // 0.41% a day from it to the close over 2016-26 while the index did not (METHODOLOGY,
        // day trading). A day trade from it would report that bias, so ETFs sit day trades out.
        let mut skipped = Vec::new();
        let etf_open = "an ETF: its official open is the pre-open auction price, which runs high (NIFTYBEES lost 0.41% a day from it to the close), so a day trade from it would mislead";
        if wants("etfs") && q.intraday {
            skipped.push(
                serde_json::json!({"symbol": "NIFTYBEES, GOLDBEES, SILVERBEES", "why": etf_open}),
            );
        } else if wants("etfs") {
            add("NIFTYBEES", "NIFTY 50 ETF (NIFTYBEES)");
            add("GOLDBEES", "Gold ETF (GOLDBEES)");
            add("SILVERBEES", "Silver ETF (SILVERBEES)");
        }
        let mut mom: Vec<_> = screened
            .iter()
            .filter(|s| s.verdict == Verdict::Consider && !s.etf && s.momentum_12_1.is_some())
            .collect();
        mom.sort_by(|a, b| {
            b.momentum_12_1
                .unwrap_or(0.0)
                .total_cmp(&a.momentum_12_1.unwrap_or(0.0))
        });
        // Only for long enough periods unless asked for, and as many as the amount carries.
        let k = if wants("momentum") && (pools.is_some() || q.days >= STOCKS_FROM_DAYS) {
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
        let shares = || {
            screened
                .iter()
                .filter(|s| s.verdict == Verdict::Consider && !s.etf)
        };
        // 0.23 pools: shares passing the 5-Star check now (nearest their breakout first), and
        // the most traded shares leaning Buy now.
        let mut five_star: Vec<(String, f64)> = if wants("five_star") {
            shares()
                .filter_map(|s| {
                    let c = store.five_star(&s.symbol)?;
                    (c.passes && c.from_resistance >= -crate::exchange::WATCH_NEAR)
                        .then(|| (s.symbol.clone(), c.from_resistance))
                })
                .collect()
        } else {
            Vec::new()
        };
        five_star.sort_by(|a, b| b.1.total_cmp(&a.1));
        let five_star: Vec<String> = five_star
            .into_iter()
            .take(stocks_for(q.amount))
            .filter_map(|(s, _)| add(&s, &s).map(|_| s))
            .collect();
        let mut liquid: Vec<_> = if wants("buy_now") {
            shares()
                .filter(|s| {
                    store.series.get(&s.symbol).is_some_and(|p| {
                        crate::exchange::lean_now(p, news.get(&s.symbol), None)["action"] == buy_now
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        liquid.sort_by(|a, b| b.median_value.total_cmp(&a.median_value));
        let buy_now_list: Vec<String> = liquid
            .iter()
            .take(stocks_for(q.amount))
            .filter_map(|s| add(&s.symbol, &s.symbol).map(|_| s.symbol.clone()))
            .collect();
        // A pick must still trade: a renamed or delisted listing keeps its old days in the
        // store, and would both price the order at an old close and cut the shared history.
        let mut picks: Vec<String> = Vec::new();
        for sym in (if wants("picks") {
            q.picks.as_deref()
        } else {
            None
        })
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
                Some(_) if q.intraday && screened.iter().any(|s| s.symbol == sym && s.etf) => {
                    skipped.push(serde_json::json!({"symbol": sym, "why": etf_open}));
                }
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
        // A day trade needs each day's open and low: only days NSE's full file covers.
        let session_maps = if q.intraday {
            holdings.iter().map(|h| store.sessions(&h.symbol)).collect()
        } else {
            Vec::new()
        };
        (
            picks,
            momentum,
            five_star,
            buy_now_list,
            skipped,
            store.days.last().copied(),
            session_maps,
        )
    };

    // Daily returns on the days every traded holding has, the last HISTORY of them.
    let traded: Vec<usize> = (0..holdings.len())
        .filter(|&i| series[i].is_some())
        .collect();
    if traded.is_empty() && last_day.is_none() {
        return Err(ApiError::bad_request(
            "the exchange data is still loading; try again in a few minutes".to_string(),
        ));
    }
    if traded.is_empty() {
        let why: Vec<String> = skipped
            .iter()
            .map(|s| {
                format!(
                    "{} is {}",
                    s["symbol"].as_str().unwrap_or(""),
                    s["why"].as_str().unwrap_or("")
                )
            })
            .collect();
        return Err(ApiError::bad_request(format!(
            "Nothing to buy among the kinds you chose{}. Choose another kind, or add your own shares.",
            if why.is_empty() {
                String::new()
            } else {
                format!(": {}", why.join("; "))
            }
        )));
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
                let drift = EQUITY_GROWTH.ln_1p() / gm_domain::asset::NSE_SESSIONS_A_YEAR;
                r.iter().map(|x| x - mean + drift).collect()
            }
        })
        .collect();

    let idx = |sym: &str| holdings.iter().position(|h| h.symbol == sym);
    let mut specs = vec![OptionSpec {
        name: "Park it in an overnight fund".to_string(),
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
    for (list, name) in [
        (&five_star, "5-Star check passed today"),
        (&buy_now_list, "Most traded shares leaning Buy now"),
    ] {
        let ids: Vec<usize> = list.iter().filter_map(|s| idx(s)).collect();
        if !ids.is_empty() {
            specs.push(OptionSpec {
                name: format!(
                    "{name}: {} at equal risk (a lean, not a proven edge)",
                    list.join(", ")
                ),
                weights: equal_risk(&ids),
            });
        }
    }
    let pick_ids: Vec<usize> = picks_all.iter().filter_map(|s| idx(s)).collect();
    if !pick_ids.is_empty() {
        specs.push(OptionSpec {
            name: format!("Your picks ({}), equal risk", picks_all.join(", ")),
            weights: equal_risk(&pick_ids),
        });
        // Your own weights for them (0.23): a pick you give no weight is left out.
        let mine = parse_weights(q.weights.as_deref().unwrap_or(""));
        let w: Vec<(usize, f64)> = picks_all
            .iter()
            .zip(&pick_ids)
            .filter_map(|(s, &i)| mine.get(s).map(|w| (i, *w)))
            .collect();
        let total: f64 = w.iter().map(|(_, x)| x).sum();
        if total > 0.0 {
            specs.push(OptionSpec {
                name: format!(
                    "Your picks at your weights ({})",
                    w.iter()
                        .map(|(i, x)| format!("{} {:.0}%", holdings[*i].symbol, x / total * 100.0))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                weights: w.iter().map(|(i, x)| (*i, x / total)).collect(),
            });
        }
    }

    // A fresh draw for every new trading day, amount and period; the same answer within one.
    let seed = gm_domain::analysis::montecarlo::data_seed(
        &format!("plan|{}|{}", q.days, picks_all.join(",")),
        &common.last().copied().unwrap_or_default().to_string(),
        q.amount,
    );
    let goal = q.goal.filter(|g| *g > 0.0);
    let n_choices = specs.len();
    // Only the pools that offered something (momentum waits for 6 months unless asked for).
    let offered = |k: &str| match k {
        "momentum" => !momentum.is_empty(),
        "five_star" => !five_star.is_empty(),
        "buy_now" => !buy_now_list.is_empty(),
        "picks" => !picks_all.is_empty(),
        _ => true,
    };
    let chosen: Vec<&str> = POOLS
        .iter()
        .filter(|(k, _)| wants(k) && offered(k))
        .map(|(_, words)| *words)
        .collect();
    // A day trade: each choice bought at the open and sold by the close on the same past
    // sessions (every traded holding's, from NSE's full file).
    let (result, fan_points, history_days) = if q.intraday {
        let traded_ids: Vec<usize> = (0..holdings.len())
            .filter(|&i| holdings[i].cash_yield.is_none())
            .collect();
        let mut days: Vec<u32> = traded_ids
            .first()
            .map(|&i| session_maps[i].keys().copied().collect())
            .unwrap_or_default();
        days.retain(|d| traded_ids.iter().all(|&i| session_maps[i].contains_key(d)));
        days.sort_unstable();
        let days = days[days.len().saturating_sub(HISTORY)..].to_vec();
        if days.len() < 60 {
            return Err(ApiError::bad_request(format!(
                "only {} past sessions have NSE's full daily file (each day's open and low) for all of these; a day trade needs 60",
                days.len()
            )));
        }
        let sessions: Vec<Vec<Session>> = (0..holdings.len())
            .map(|i| {
                if holdings[i].cash_yield.is_some() {
                    Vec::new()
                } else {
                    days.iter().map(|d| session_maps[i][d]).collect()
                }
            })
            .collect();
        let n = days.len();
        let r = tokio::task::spawn_blocking(move || {
            plan_intraday(
                &holdings,
                &sessions,
                &specs,
                q.amount,
                max_loss,
                goal,
                gm_domain::asset::EQUITY_INTRADAY.rate,
            )
        })
        .await
        .map_err(|e| ApiError::bad_request(format!("plan task failed: {e}")))?;
        (r, None, n)
    } else {
        let days = q.days;
        let r = tokio::task::spawn_blocking(move || {
            let p = plan(
                &holdings, &returns, &specs, q.amount, days, max_loss, goal, seed,
            );
            // The pick along the way: the same futures, at up to 60 days.
            let f = fan(
                &holdings,
                &returns,
                &specs[p.pick],
                q.amount,
                days,
                p.options[p.pick].stop,
                seed,
            );
            (p, f)
        })
        .await
        .map_err(|e| ApiError::bad_request(format!("plan task failed: {e}")))?;
        (r.0, Some(r.1), common.len())
    };
    // What each order does to its own price (square-root law).
    let mut result = result;
    for o in &mut result.options {
        for b in &mut o.bought {
            if let Some((sd, v)) = liquidity.get(&b.symbol) {
                b.impact = gm_domain::analysis::impact::impact(b.amount, *v, *sd);
            }
        }
    }
    let how = how_chosen(
        &chosen,
        n_choices,
        q.intraday,
        history_days,
        max_loss,
        goal,
        &result,
    );
    let (period, best_outside) = period_words(&result, q.intraday);
    Ok(Json(serde_json::json!({
        "cash_funds": cash_funds,
        "period": period,
        "best_outside": best_outside,
        "plan": result,
        "intraday": q.intraday,
        "fan": fan_points,
        "how": how,
        "pools": POOLS.iter().filter(|(k, _)| wants(k)).map(|(k, _)| *k).collect::<Vec<_>>(),
        "history_days": history_days,
        "track_record": (!q.intraday).then(|| track_record(q.days, max_loss / q.amount)).flatten(),
        "evidence": q.intraday.then_some(gm_domain::analysis::plain::SHORT_TERM_EVIDENCE),
        "choices_why": (!q.intraday && pools.is_none()).then(|| choices_why(q.days, q.amount)),
        "skipped_picks": skipped,
        "leans": leans,
        "prices_as_of": last_day,
        "sell_by": if q.intraday { None } else { last_day.map(|d| sell_by(d, q.days)) },
        "method": if q.intraday { INTRADAY_METHOD } else { METHOD },
    })))
}

/// What the chosen period means, in rupees (0.29), and the best choice outside the loss limit.
/// Short periods: what trading costs against what a share index typically does in that time,
/// beside the overnight fund. Every period: if a choice beyond the limit does better, what it
/// would take to accept it (the average of its worst 5 futures in 100).
fn period_words(
    p: &gm_domain::analysis::planner::Plan,
    intraday: bool,
) -> (Option<String>, Option<serde_json::Value>) {
    if intraday || p.options.is_empty() {
        return (None, None);
    }
    let rs = |v: f64| {
        format!(
            "{}₹{}",
            if v < 0.0 { "−" } else { "+" },
            gm_domain::analysis::plain::group(v.abs().round())
        )
    };
    let pick = &p.options[p.pick];
    let nifty = p.options.iter().find(|o| o.name.contains("NIFTY 50 ETF"));
    let days = match p.days {
        1 => "1 day".to_string(),
        d => format!("{d} days"),
    };
    let period = match nifty {
        Some(n) if p.days < SHORT_DAYS => Some(format!(
            "Over {days}, buying and selling the NIFTY 50 ETF costs about {} ({:.2}% of the money). Its typical result after costs is {}, a profit in {:.0}% of futures; {} gives {}. {}",
            rs(n.costs).trim_start_matches('+'),
            n.costs / p.amount * 100.0,
            rs(n.median),
            n.profit_chance * 100.0,
            pick.name
                .trim_start_matches("Park it in ")
                .trim_start_matches("All in "),
            rs(pick.median),
            if pick.name.starts_with("Park it") {
                "Over a few days costs outweigh what shares typically earn, and no tested signal changes that, so the money is parked."
            } else {
                "That choice gives the better typical result after costs here."
            }
        )),
        _ => Some(format!(
            "Over {days}, the typical result after costs is {} for the pick, a profit in {:.0}% of futures.",
            rs(pick.median),
            pick.profit_chance * 100.0
        )),
    };
    let outside = p
        .options
        .iter()
        .filter(|o| !o.within_limit && o.median > pick.median)
        .max_by(|a, b| a.median.total_cmp(&b.median))
        .map(|o| {
            serde_json::json!({
                "name": o.name, "median": o.median, "profit_chance": o.profit_chance, "worst_5_avg": o.worst_5_avg,
                "words": format!(
                    "If you can accept losing about {} in a bad case (the average of the worst 5 futures in 100): {}. Typically {}, a profit in {:.0}% of futures.",
                    rs(o.worst_5_avg.min(0.0)).trim_start_matches(['−', '+']),
                    o.name,
                    rs(o.median),
                    o.profit_chance * 100.0
                ),
            })
        });
    (period, outside)
}

/// Under a month, the period line compares trading costs with what shares typically do.
const SHORT_DAYS: usize = 21;

const METHOD: &str = "10,000 futures per choice, drawn in week-long blocks from the same past days for every holding (so they move together as they did), each holding given the market's long-run growth (11.5% a year) rather than its own recent run, bought in whole units, with delivery costs (0.25%) and the DP charge (₹15.93) per holding sold; the overnight fund grows at its recent yield. Every share gets the same growth because no tested signal has shown one share beats another; today's leans decide which shares are offered (a momentum share must lean Buy now; news is shown beside it as context) and are shown beside each, not the odds. A choice that breaks your limit when held to the end is tried with a stop-loss: each holding sold at the first day's close at or below the same share under its buy price (a gap past the stop taken in full), at the widest such stop that keeps the average of the worst 5% of futures within your limit. The pick, among choices within your limit: with a profit goal, the one most likely to end at or above it; otherwise the best typical result.";

const INTRADAY_METHOD: &str = "Each choice bought at the open and sold at the close, on every past session that NSE's full daily file covers for all its holdings: what open-to-close actually did, with no growth added. Intraday costs (0.126% a round trip: brokerage, STT on the sell, exchange and SEBI fees, stamp, GST, a spread allowance; no DP charge). A choice that breaks your limit is tried with a stop-loss: sold that day if the price falls the stop's share below the open (the day's low reaching it). The pick, among choices within your limit: with a profit goal, the one most likely to reach it; otherwise the best typical result.";

/// "How this plan was chosen", step by step with this plan's own numbers (0.23).
fn how_chosen(
    chosen: &[&str],
    n_choices: usize,
    intraday: bool,
    history_days: usize,
    max_loss: f64,
    goal: Option<f64>,
    p: &gm_domain::analysis::planner::Plan,
) -> Vec<String> {
    let pick = &p.options[p.pick];
    let n_within = p.options.iter().filter(|o| o.within_limit).count();
    let n_stopped = p.options.iter().filter(|o| o.stop.is_some()).count();
    vec![
        format!("1. Candidates: {n_choices} choices, from {}.", chosen.join(", ")),
        "2. Within a choice, each holding is sized to add the same swing (equal risk), allowing for how they move together; your own weights where you set them.".to_string(),
        if intraday {
            format!("3. Each choice traded open to close on each of the last {history_days} sessions with each day's open and low, after intraday costs of 0.126%.")
        } else {
            format!("3. Each choice played out 10,000 times on the last {history_days} trading days, drawn in 5-day blocks so holdings move together as they did, after delivery costs; every holding grows at 11.5% a year (NIFTY 50's ten-year average), because no tested signal beat costs.")
        },
        format!(
            "4. Your limit: the average of the worst 5% must lose no more than ₹{max_loss:.0}. {n_within} of {n_choices} choices are within it{}.",
            if n_stopped > 0 { format!(", {n_stopped} of them only with a stop-loss (the widest that keeps the limit)") } else { String::new() }
        ),
        match goal {
            Some(g) => format!("5. The pick: among those, the most likely to make ₹{g:.0}: {} ({:.0}% of the time).", pick.name, pick.goal_chance.unwrap_or(0.0) * 100.0),
            None => format!(
                "5. The pick: among those, the best typical result after costs: {} (typical {}₹{:.0}).",
                pick.name,
                if pick.median < 0.0 { "−" } else { "+" },
                pick.median.abs()
            ),
        },
    ]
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
