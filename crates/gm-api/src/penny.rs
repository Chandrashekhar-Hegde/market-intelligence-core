//! Penny shares with potential (0.29): Yahoo's statements as the rule's inputs, as published by a
//! date. The rule itself is `gm_domain::analysis::potential`; `bin/potential --penny` tests it
//! and the server applies it to today's prices.
use chrono::{Duration, NaiveDate};
use gm_domain::analysis::potential::{Business, Market, Quote};
use gm_integrations::yahoo::{Fundamentals, Period};

/// A period's results count this many days after it ends (CHART-TO-QUANT §15 step 8).
pub const PUBLISHED_DAYS: i64 = 90;

/// The company's numbers as known on `as_of`: the last 4 quarters against the 4 before when
/// Yahoo has 8 in a row, otherwise the last two years. None for lenders and investment
/// companies (their statements have no current assets) and when a needed line is missing.
pub fn business_of(f: &Fundamentals, as_of: NaiveDate) -> Option<Business> {
    let cut = as_of - Duration::days(PUBLISHED_DAYS);
    let v = |p: &Period, k: &str| p.values.get(k).copied();
    let years: Vec<&Period> = f.annual.iter().filter(|p| p.end <= cut).collect();
    let last_year = *years.last()?;
    if !last_year.values.contains_key("CurrentAssets") {
        return None;
    }
    let quarters: Vec<&Period> = f
        .quarterly
        .iter()
        .filter(|p| p.end <= cut && p.values.contains_key("TotalRevenue"))
        .collect();
    let by_quarter = (quarters.len() >= 8)
        .then(|| &quarters[quarters.len() - 8..])
        // Eight in a row: the first ends about two years before the last.
        .filter(|q| (q[7].end - q[0].end).num_days() <= 2 * 366)
        .and_then(|q| {
            let sum = |ps: &[&Period], k: &str| ps.iter().map(|p| v(p, k)).sum::<Option<f64>>();
            Some((
                sum(&q[4..], "TotalRevenue")?,
                sum(&q[..4], "TotalRevenue")?,
                sum(&q[4..], "NetIncome")?,
            ))
        });
    let (sales_now, sales_before, profit_now) = match by_quarter {
        Some(t) => t,
        None => {
            let before = *years.get(years.len().checked_sub(2)?)?;
            (
                v(last_year, "TotalRevenue")?,
                v(before, "TotalRevenue")?,
                v(last_year, "NetIncome")?,
            )
        }
    };
    // The latest balance sheet: a quarter's when it is newer than the year's.
    let sheet = quarters
        .iter()
        .rev()
        .find(|p| p.values.contains_key("StockholdersEquity") && p.end > last_year.end)
        .copied()
        .unwrap_or(last_year);
    Some(Business {
        sales_now,
        sales_before,
        profit_now,
        cash_flow: v(last_year, "OperatingCashFlow")?,
        equity: v(sheet, "StockholdersEquity")?,
        debt: v(sheet, "TotalDebt").unwrap_or(0.0),
    })
}

/// Today's check of every tradeable penny share, and the possible multibaggers, on NSE, NYSE and
/// NASDAQ (built every 12 hours from live prices; see `spawn`).
pub(crate) type Shared = std::sync::Arc<std::sync::RwLock<Option<serde_json::Value>>>;
const SNAPSHOT: &str = "penny.json";
/// Rebuilt this often; statements change quarterly, prices daily.
const EVERY: std::time::Duration = std::time::Duration::from_secs(12 * 3600);
/// A run that couldn't check enough is tried again this soon.
const RETRY: std::time::Duration = std::time::Duration::from_secs(15 * 60);
/// A pause between statement requests, to be a polite client.
const PACE: std::time::Duration = std::time::Duration::from_millis(500);
/// A list older than this is out of date: rebuilt at once after a restart, and flagged.
pub(crate) const STALE_HOURS: i64 = 24;

/// The 0.28 multibagger rule (Yartseva 2025, `bin/potential`, CONSTANTS): small, profitable,
/// free-cash-flow yield 5%+, price-to-book 3 or less, sales and profit each up 15%+, debt at
/// most half of equity; no lenders.
pub const SMALL_INR: f64 = 5.0e10;
pub const SMALL_USD: f64 = 2.0e9;
const FCF_YIELD: f64 = 0.05;
const MAX_PB: f64 = 3.0;
const GROWTH: f64 = 0.15;
const MAX_DE: f64 = 0.5;

/// The multibagger rule on the last two years published by `as_of`, at `price`: Some((passes,
/// worth)) when the data is there.
pub fn multibagger(
    f: &Fundamentals,
    as_of: NaiveDate,
    price: f64,
    small: f64,
) -> Option<(bool, f64)> {
    let cutoff = as_of - Duration::days(PUBLISHED_DAYS);
    let years: Vec<&Period> = f.annual.iter().filter(|p| p.end <= cutoff).collect();
    let (prev, last) = (*years.get(years.len().checked_sub(2)?)?, *years.last()?);
    if !last.values.contains_key("CurrentAssets") {
        return None;
    }
    let v = |p: &Period, k: &str| p.values.get(k).copied();
    let (rev_a, prof_a) = (v(prev, "TotalRevenue")?, v(prev, "NetIncome")?);
    let (rev_b, prof_b, fcf) = (
        v(last, "TotalRevenue")?,
        v(last, "NetIncome")?,
        v(last, "FreeCashFlow")?,
    );
    let (equity, shares) = (
        v(last, "StockholdersEquity")?,
        v(last, "OrdinarySharesNumber")?,
    );
    let debt = v(last, "TotalDebt").unwrap_or(0.0);
    let cap = price * shares;
    if !(cap > 0.0 && equity > 0.0 && rev_a > 0.0 && prof_a > 0.0) {
        return None;
    }
    let pass = cap < small
        && prof_b > 0.0
        && fcf / cap >= FCF_YIELD
        && cap / equity <= MAX_PB
        && rev_b / rev_a - 1.0 >= GROWTH
        && prof_b / prof_a - 1.0 >= GROWTH
        && debt / equity <= MAX_DE;
    Some((pass, cap))
}

pub(crate) fn load_snapshot(state: &crate::AppState) {
    if let Some(dir) = &state.data_dir
        && let Ok(bytes) = std::fs::read(dir.join(SNAPSHOT))
        && let Ok(v) = serde_json::from_slice(&bytes)
    {
        *state.penny.write().expect("penny lock") = Some(v);
    }
}

/// Hours since the list in memory was built (None when there is none).
pub(crate) fn age_hours(state: &crate::AppState) -> Option<i64> {
    let live = state.penny.read().expect("penny lock");
    let at = live.as_ref()?["as_of"]
        .as_str()?
        .parse::<chrono::DateTime<chrono::Utc>>()
        .ok()?;
    Some((chrono::Utc::now() - at).num_hours())
}

/// Every 12 hours from live prices. After a restart the saved list is shown only if it is under
/// 12 hours old; otherwise it is rebuilt as soon as NSE's store and the US boards are loaded. A
/// run that checks too little (stores empty, Yahoo failing) keeps the last good list and is
/// tried again in 15 minutes.
pub(crate) fn spawn(state: crate::AppState) {
    tokio::spawn(async move {
        // Wait for the prices to be loaded (at most 30 minutes).
        for _ in 0..60 {
            let nse = !state.exchange.read().expect("exchange lock").1.is_empty();
            let us = state
                .markets
                .read()
                .expect("markets lock")
                .get("nyse")
                .is_some_and(|b| !b.items.is_empty());
            if nse && us {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        }
        // A saved list is trusted only if this job made it (it records how many it checked and
        // the multibaggers) with both US boards complete, and it is under 12 hours old.
        let complete = state
            .penny
            .read()
            .expect("penny lock")
            .as_ref()
            .is_some_and(|v| {
                v.get("checked").is_some()
                    && v.get("multibaggers").is_some()
                    && ["NYSE", "NASDAQ"]
                        .iter()
                        .all(|m| v["markets"].get(*m).is_some())
            });
        if complete && age_hours(&state).is_some_and(|h| h < 12) {
            tokio::time::sleep(EVERY).await;
        }
        loop {
            let v = build(&state).await;
            let ok = v["checked"].as_u64().unwrap_or(0) > 0
                && v["failed_share"].as_f64().unwrap_or(1.0) < 0.5;
            if ok {
                if let Some(dir) = &state.data_dir
                    && let Ok(bytes) = serde_json::to_vec(&v)
                    && let Err(error) = crate::write_atomic(&dir.join(SNAPSHOT), &bytes)
                {
                    tracing::warn!(%error, "penny list not saved");
                }
                *state.penny.write().expect("penny lock") = Some(v);
                // While a US board is still filling, the US lists are partial: again within the hour.
                let filling = {
                    let boards = state.markets.read().expect("markets lock");
                    ["nyse", "nasdaq"]
                        .iter()
                        .any(|c| boards.get(*c).is_none_or(|b| b.refreshed.is_none()))
                };
                tokio::time::sleep(if filling {
                    std::time::Duration::from_secs(3600)
                } else {
                    EVERY
                })
                .await;
            } else {
                tracing::warn!(checked = %v["checked"], failed = %v["failed_share"], "penny check fell short; the last list stays, retrying");
                if let Some(live) = state.penny.write().expect("penny lock").as_mut() {
                    live["last_problem"] = serde_json::json!({"at": chrono::Utc::now(), "checked": v["checked"], "failed_share": v["failed_share"]});
                }
                tokio::time::sleep(RETRY).await;
            }
        }
    });
}

/// One share to check: board label, market, Yahoo symbol, name, quote; and whether it is a
/// penny share (otherwise only the multibagger rule applies).
struct Candidate {
    label: &'static str,
    market: Market,
    symbol: String,
    name: Option<String>,
    quote: Quote,
    penny: bool,
}

/// Every share to check today, from live prices: penny shares on NSE, NYSE and NASDAQ, and the
/// multibagger rule's universe (NSE: ₹1 crore a day; US: $1 million a day).
fn candidates(state: &crate::AppState) -> Vec<Candidate> {
    use gm_domain::analysis::potential::is_penny;
    let mut out = Vec::new();
    {
        let guard = state.exchange.read().expect("exchange lock");
        let (store, screened) = &*guard;
        for s in screened.iter().filter(|s| !s.etf) {
            let Some(pts) = store.series.get(&s.symbol) else {
                continue;
            };
            let mut v: Vec<f64> = pts[pts.len().saturating_sub(20)..]
                .iter()
                .map(|p| f64::from(p.3))
                .collect();
            v.sort_by(f64::total_cmp);
            let q = Quote {
                price: s.last_close,
                traded: v.get(v.len() / 2).copied().unwrap_or(0.0),
                swing: s.vol_annual,
                from_high: s.from_high_2y.unwrap_or(0.0),
            };
            let penny = is_penny(&q, Market::Nse);
            if penny || q.traded >= 1e7 {
                out.push(Candidate {
                    label: "NSE",
                    market: Market::Nse,
                    symbol: format!("{}.NS", s.symbol),
                    name: store.names.get(&s.symbol).cloned(),
                    quote: q,
                    penny,
                });
            }
        }
    }
    let boards = state.markets.read().expect("markets lock");
    for (code, label) in [("nyse", "NYSE"), ("nasdaq", "NASDAQ")] {
        let Some(b) = boards.get(code) else { continue };
        for s in b.items.iter().filter(|s| !s.etf) {
            // Boards keep the year's median traded value in rupees: back to dollars.
            let q = Quote {
                price: s.last_close,
                traded: if b.inr_rate > 0.0 {
                    s.median_value / b.inr_rate
                } else {
                    0.0
                },
                swing: s.vol_annual,
                from_high: s.from_high_2y.unwrap_or(0.0),
            };
            let penny = is_penny(&q, Market::Us);
            if penny || q.traded >= 1e6 {
                out.push(Candidate {
                    label,
                    market: Market::Us,
                    symbol: s.symbol.clone(),
                    name: b.names.get(&s.symbol).cloned(),
                    quote: q,
                    penny,
                });
            }
        }
    }
    out
}

/// Every candidate checked with its latest statements: the penny rule for penny shares, the
/// multibagger rule for every company small enough.
pub(crate) async fn build(state: &crate::AppState) -> serde_json::Value {
    use gm_domain::analysis::potential::check;
    let started = chrono::Utc::now();
    let today = started.date_naive();
    let list = candidates(state);
    tracing::info!(n = list.len(), "penny and multibagger check starting");
    let mut markets: std::collections::BTreeMap<&str, Vec<serde_json::Value>> = Default::default();
    let mut multi: std::collections::BTreeMap<&str, Vec<serde_json::Value>> = Default::default();
    let (mut asked, mut failed) = (0usize, 0usize);
    for c in &list {
        asked += 1;
        let f = match state.yahoo.fundamentals(&c.symbol).await {
            Ok(f) => Some(f),
            Err(_) => {
                failed += 1;
                None
            }
        };
        if c.penny {
            let b = f.as_deref().and_then(|f| business_of(f, today));
            let verdict = check(&c.quote, b.as_ref(), c.market);
            markets.entry(c.label).or_default().push(serde_json::json!({
                "symbol": c.symbol, "name": c.name, "price": c.quote.price, "traded": c.quote.traded, "swing": c.quote.swing,
                "from_high": c.quote.from_high, "passes": verdict.is_ok(), "why_not": verdict.err(),
                "business": b.map(|b| serde_json::json!({"sales_now": b.sales_now, "sales_before": b.sales_before,
                    "profit_now": b.profit_now, "cash_flow": b.cash_flow, "equity": b.equity, "debt": b.debt})),
            }));
        }
        let small = if c.market == Market::Nse {
            SMALL_INR
        } else {
            SMALL_USD
        };
        if let Some((true, cap)) = f
            .as_deref()
            .and_then(|f| multibagger(f, today, c.quote.price, small))
        {
            multi.entry(c.label).or_default().push(serde_json::json!({
                "symbol": c.symbol, "name": c.name, "cap": cap, "price": c.quote.price,
                "currency": if c.market == Market::Nse { "INR" } else { "USD" },
            }));
        }
        tokio::time::sleep(PACE).await;
    }
    let failed_share = if asked > 0 {
        failed as f64 / asked as f64
    } else {
        1.0
    };
    tracing::info!(asked, failed, "penny and multibagger check done");
    serde_json::json!({
        "as_of": chrono::Utc::now(), "started": started, "checked": asked, "failed_share": failed_share,
        "markets": markets, "multibaggers": multi,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn period(end: &str, kv: &[(&str, f64)]) -> Period {
        Period {
            end: end.parse().unwrap(),
            values: kv
                .iter()
                .map(|(k, v)| (k.to_string(), *v))
                .collect::<BTreeMap<_, _>>(),
        }
    }

    #[test]
    fn statements_as_published_by_a_date() {
        let year = |end: &str, sales: f64, profit: f64| {
            period(
                end,
                &[
                    ("TotalRevenue", sales),
                    ("NetIncome", profit),
                    ("OperatingCashFlow", 4.0),
                    ("StockholdersEquity", 50.0),
                    ("TotalDebt", 10.0),
                    ("CurrentAssets", 30.0),
                ],
            )
        };
        let mut f = Fundamentals {
            symbol: "X.NS".into(),
            currency: Some("INR".into()),
            annual: vec![
                year("2023-03-31", 100.0, -2.0),
                year("2024-03-31", 125.0, 3.0),
                year("2025-03-31", 150.0, 6.0),
            ],
            quarterly: vec![],
        };
        // On 1 Jul 2024 the year to March 2024 is published (90 days): a turnaround, sales +25%.
        let b = business_of(&f, "2024-07-01".parse().unwrap()).unwrap();
        assert_eq!(
            (b.sales_now, b.sales_before, b.profit_now),
            (125.0, 100.0, 3.0)
        );
        // On 15 Jun 2024 it isn't yet: only one year, so nothing to compare.
        assert!(business_of(&f, "2024-06-15".parse().unwrap()).is_none());
        // Eight quarters in a row win over the years.
        f.quarterly = (0..8)
            .map(|k| {
                let end = [
                    "2024-06-30",
                    "2024-09-30",
                    "2024-12-31",
                    "2025-03-31",
                    "2025-06-30",
                    "2025-09-30",
                    "2025-12-31",
                    "2026-03-31",
                ][k];
                period(
                    end,
                    &[
                        ("TotalRevenue", if k < 4 { 10.0 } else { 15.0 }),
                        ("NetIncome", 1.0),
                        ("StockholdersEquity", 60.0),
                    ],
                )
            })
            .collect();
        let b = business_of(&f, "2026-07-01".parse().unwrap()).unwrap();
        assert_eq!(
            (b.sales_now, b.sales_before, b.profit_now, b.equity),
            (60.0, 40.0, 4.0, 60.0)
        );
        // A lender: no current assets.
        for y in &mut f.annual {
            y.values.remove("CurrentAssets");
        }
        assert!(business_of(&f, "2026-07-01".parse().unwrap()).is_none());
    }

    #[test]
    fn the_multibagger_rule_reads_two_published_years() {
        let year = |end: &str, sales: f64, profit: f64| {
            period(
                end,
                &[
                    ("TotalRevenue", sales),
                    ("NetIncome", profit),
                    ("FreeCashFlow", 8.0),
                    ("StockholdersEquity", 100.0),
                    ("TotalDebt", 20.0),
                    ("CurrentAssets", 30.0),
                    ("OrdinarySharesNumber", 10.0),
                ],
            )
        };
        let f = Fundamentals {
            symbol: "X.NS".into(),
            currency: Some("INR".into()),
            annual: vec![
                year("2024-03-31", 100.0, 10.0),
                year("2025-03-31", 120.0, 12.0),
            ],
            quarterly: vec![],
        };
        let day = "2025-07-01".parse().unwrap();
        // Worth 10 × 15 = 150: FCF yield 5.3%, P/B 1.5, growth 20%, D/E 0.2: passes.
        assert_eq!(multibagger(&f, day, 15.0, SMALL_INR), Some((true, 150.0)));
        // Too dear: worth 300 makes the FCF yield 2.7%.
        assert_eq!(multibagger(&f, day, 30.0, SMALL_INR), Some((false, 300.0)));
        // Too big for the market's line.
        assert_eq!(multibagger(&f, day, 15.0, 100.0).map(|x| x.0), Some(false));
    }
}
