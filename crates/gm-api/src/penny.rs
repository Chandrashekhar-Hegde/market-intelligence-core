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

/// Today's check of every tradeable penny share on NSE, NYSE and NASDAQ (built daily).
pub(crate) type Shared = std::sync::Arc<std::sync::RwLock<Option<serde_json::Value>>>;
const SNAPSHOT: &str = "penny.json";
/// Rebuilt this often; statements change quarterly, prices daily.
const EVERY: std::time::Duration = std::time::Duration::from_secs(12 * 3600);
/// A pause between statement requests, to be a polite client.
const PACE: std::time::Duration = std::time::Duration::from_millis(500);

pub(crate) fn load_snapshot(state: &crate::AppState) {
    if let Some(dir) = &state.data_dir
        && let Ok(bytes) = std::fs::read(dir.join(SNAPSHOT))
        && let Ok(v) = serde_json::from_slice(&bytes)
    {
        *state.penny.write().expect("penny lock") = Some(v);
    }
}

pub(crate) fn spawn(state: crate::AppState) {
    tokio::spawn(async move {
        // Let the NSE store and the US boards load first.
        tokio::time::sleep(std::time::Duration::from_secs(10 * 60)).await;
        loop {
            let v = build(&state).await;
            if let Some(dir) = &state.data_dir
                && let Ok(bytes) = serde_json::to_vec(&v)
                && let Err(error) = crate::write_atomic(&dir.join(SNAPSHOT), &bytes)
            {
                tracing::warn!(%error, "penny list not saved");
            }
            *state.penny.write().expect("penny lock") = Some(v);
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// (board label, market, Yahoo symbol, name, quote) for every tradeable penny share today.
fn candidates(
    state: &crate::AppState,
) -> Vec<(&'static str, Market, String, Option<String>, Quote)> {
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
            if is_penny(&q, Market::Nse) {
                out.push((
                    "NSE",
                    Market::Nse,
                    format!("{}.NS", s.symbol),
                    store.names.get(&s.symbol).cloned(),
                    q,
                ));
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
            if is_penny(&q, Market::Us) {
                out.push((
                    label,
                    Market::Us,
                    s.symbol.clone(),
                    b.names.get(&s.symbol).cloned(),
                    q,
                ));
            }
        }
    }
    out
}

/// Every tradeable penny share checked against the rule with its latest statements.
pub(crate) async fn build(state: &crate::AppState) -> serde_json::Value {
    use gm_domain::analysis::potential::check;
    let today = chrono::Utc::now().date_naive();
    let list = candidates(state);
    tracing::info!(n = list.len(), "penny check starting");
    let mut markets: std::collections::BTreeMap<&str, Vec<serde_json::Value>> = Default::default();
    for (label, market, sym, name, q) in list {
        let f = state.yahoo.fundamentals(&sym).await.ok();
        let b = f.as_deref().and_then(|f| business_of(f, today));
        let verdict = check(&q, b.as_ref(), market);
        markets.entry(label).or_default().push(serde_json::json!({
            "symbol": sym, "name": name, "price": q.price, "traded": q.traded, "swing": q.swing,
            "from_high": q.from_high, "passes": verdict.is_ok(), "why_not": verdict.err(),
            "business": b.map(|b| serde_json::json!({"sales_now": b.sales_now, "sales_before": b.sales_before,
                "profit_now": b.profit_now, "cash_flow": b.cash_flow, "equity": b.equity, "debt": b.debt})),
        }));
        tokio::time::sleep(PACE).await;
    }
    serde_json::json!({ "as_of": chrono::Utc::now(), "markets": markets })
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
}
