//! Mutual funds from AMFI: direct-growth schemes with their 1-month, 3-month and 1-year returns,
//! grouped by what they are for: parking money for days or weeks (overnight and liquid funds),
//! or following an index for years (index funds and ETFs, compared within the same index, where
//! the gap between funds is mostly their costs). Active funds are listed with the evidence that
//! most trail their index after costs.

use std::time::Duration;

use axum::{
    Json,
    extract::{Query, State},
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::AppState;

const SNAPSHOT: &str = "funds.json";
/// AMFI publishes the day's NAVs late in the evening; refreshing four times a day catches them.
const REFRESH: Duration = Duration::from_secs(6 * 3600);
/// After a failure, try again soon rather than in six hours.
const RETRY: Duration = Duration::from_secs(10 * 60);

/// Indices people follow with index funds, longest names first so "Nifty 50" doesn't swallow
/// "Nifty Next 50" or "Nifty 500".
const INDICES: [&str; 15] = [
    "Nifty 50 Equal Weight",
    "Nifty Next 50",
    "Nifty Midcap 150",
    "Nifty Smallcap 250",
    "Nifty 500",
    "Nifty 100",
    "Nifty Bank",
    "Nifty IT",
    "Nifty 50",
    "Sensex",
    "Nasdaq 100",
    "S&P 500",
    "Gold",
    "Silver",
    "Nifty Midcap",
];

/// Factor versions of an index, which follow different shares.
const FACTORS: [&str; 8] = [
    "Equal Weight",
    "Quality 30",
    "Low Volatility 30",
    "Momentum 30",
    "Value 20",
    "Alpha 30",
    "Alpha 50",
    "Alpha Low Volatility",
];

/// The order index groups are shown in: the broad Indian market first.
fn index_rank(index: Option<&str>) -> usize {
    const ORDER: [&str; 14] = [
        "Nifty 50",
        "Sensex",
        "Nifty Next 50",
        "Nifty 100",
        "Nifty 500",
        "Nifty Midcap 150",
        "Nifty Smallcap 250",
        "Nifty Bank",
        "Nifty IT",
        "Nasdaq 100",
        "S&P 500",
        "Gold",
        "Silver",
        "Nifty Midcap",
    ];
    index
        .and_then(|i| ORDER.iter().position(|o| *o == i))
        .unwrap_or(ORDER.len())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fund {
    pub code: u32,
    pub name: String,
    pub category: String,
    pub nav: f64,
    pub date: NaiveDate,
    pub return_1m: Option<f64>,
    pub return_3m: Option<f64>,
    pub return_1y: Option<f64>,
    /// parking | index | active
    pub use_for: String,
    /// For index funds: the index followed.
    pub index: Option<String>,
    /// NAV every 4 weeks over the past year, oldest first, ending today (0.23): a sparkline.
    #[serde(default)]
    pub spark: Vec<f64>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Funds {
    pub as_of: Option<NaiveDate>,
    pub items: Vec<Fund>,
}

pub type Shared = std::sync::Arc<std::sync::RwLock<Funds>>;

fn use_for(category: &str, name: &str) -> (String, Option<String>) {
    let c = category.to_ascii_lowercase();
    if c.contains("overnight fund") || c.contains("liquid fund") {
        return ("parking".into(), None);
    }
    if c.contains("index fund") || c.contains("etf") {
        let lower = name.to_ascii_lowercase();
        let base = INDICES
            .iter()
            .find(|i| lower.contains(&i.to_ascii_lowercase()));
        // A factor version follows a different index: "Nifty 100 Low Volatility 30" is not the Nifty 100.
        let factor = FACTORS
            .iter()
            .find(|f| lower.contains(&f.to_ascii_lowercase()));
        let index = base.map(|b| match factor {
            Some(f) if !b.contains(f) => format!("{b} {f}"),
            _ => b.to_string(),
        });
        return ("index".into(), index);
    }
    ("active".into(), None)
}

async fn build() -> Result<Funds, gm_integrations::ProviderError> {
    use gm_integrations::amfi::{nav_all, nav_on};
    let http = gm_integrations::bhavcopy::client();
    let all = nav_all(&http).await?;
    // The date most schemes carry: a few rows in AMFI's file are dated oddly (even ahead).
    let mut counts: std::collections::HashMap<NaiveDate, usize> = std::collections::HashMap::new();
    for s in &all {
        *counts.entry(s.date).or_default() += 1;
    }
    let latest = counts
        .into_iter()
        .max_by_key(|(d, n)| (*n, *d))
        .map(|(d, _)| d);
    let Some(today) = latest else {
        return Ok(Funds::default());
    };
    let back = |days: u64| today - chrono::Days::new(days);
    let (m1, m3, y1) = (
        nav_on(&http, back(30)).await?,
        nav_on(&http, back(91)).await?,
        nav_on(&http, back(365)).await?,
    );
    // A NAV every 4 weeks for a year (12 files, oldest first); one that fails leaves a gap.
    let mut past = Vec::new();
    for k in (1..=12u64).rev() {
        past.push(nav_on(&http, back(28 * k)).await.unwrap_or_default());
    }
    let ret = |then: &std::collections::HashMap<u32, f64>, code: u32, nav: f64| {
        then.get(&code).filter(|v| **v > 0.0).map(|v| nav / v - 1.0)
    };
    let items = all
        .into_iter()
        .filter(|s| s.direct_growth() && s.nav > 0.0)
        .map(|s| {
            let (use_for, index) = use_for(&s.category, &s.name);
            Fund {
                return_1m: ret(&m1, s.code, s.nav),
                return_3m: ret(&m3, s.code, s.nav),
                return_1y: ret(&y1, s.code, s.nav),
                spark: past
                    .iter()
                    .filter_map(|m| m.get(&s.code).copied().filter(|v| *v > 0.0))
                    .chain([s.nav])
                    .collect(),
                code: s.code,
                name: s.name,
                category: s.category,
                nav: s.nav,
                date: s.date,
                use_for,
                index,
            }
        })
        .collect();
    Ok(Funds {
        as_of: latest,
        items,
    })
}

/// The saved fund list from the data volume.
pub fn load_snapshot(state: &AppState) {
    if let Some(dir) = &state.data_dir
        && let Ok(bytes) = std::fs::read(dir.join(SNAPSHOT))
        && let Ok(f) = serde_json::from_slice::<Funds>(&bytes)
    {
        *state.funds.write().expect("funds lock") = f;
    }
}

pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        loop {
            let mut wait = REFRESH;
            match build().await {
                Ok(f) if !f.items.is_empty() => {
                    tracing::info!(n = f.items.len(), as_of = ?f.as_of, "funds refreshed");
                    if let Some(dir) = &state.data_dir
                        && let Err(error) = crate::write_atomic(
                            &dir.join(SNAPSHOT),
                            &serde_json::to_vec(&f).unwrap_or_default(),
                        )
                    {
                        tracing::warn!(%error, "funds not saved");
                    }
                    *state.funds.write().expect("funds lock") = f;
                }
                Ok(_) => {
                    tracing::warn!("funds: AMFI returned no schemes");
                    wait = RETRY;
                }
                Err(error) => {
                    tracing::warn!(%error, "funds: AMFI not reached; keeping the last list, retrying in 10 min");
                    wait = RETRY;
                }
            }
            tokio::time::sleep(wait).await;
        }
    });
}

#[derive(Debug, Deserialize)]
pub struct FundsQuery {
    /// parking | index | active (default parking).
    #[serde(rename = "use")]
    use_for: Option<String>,
    q: Option<String>,
    limit: Option<usize>,
}

/// Funds for one use, best first: parking by 3-month return; index funds grouped by index, by
/// 1-year return within the group (same index, so the gap is costs and tracking); active funds
/// by 1-year return, with the evidence that most trail their index.
pub async fn funds(
    State(state): State<AppState>,
    Query(q): Query<FundsQuery>,
) -> Json<serde_json::Value> {
    let f = state.funds.read().expect("funds lock").clone();
    let use_for = q.use_for.as_deref().unwrap_or("parking");
    let needle = q.q.as_deref().map(str::to_ascii_lowercase);
    let mut items: Vec<&Fund> = f
        .items
        .iter()
        .filter(|x| x.use_for == use_for)
        .filter(|x| {
            needle
                .as_ref()
                .is_none_or(|n| x.name.to_ascii_lowercase().contains(n.as_str()))
        })
        .collect();
    let key = |x: &Fund| match use_for {
        "parking" => x.return_3m.unwrap_or(f64::MIN),
        _ => x.return_1y.unwrap_or(f64::MIN),
    };
    items.sort_by(|a, b| {
        index_rank(a.index.as_deref())
            .cmp(&index_rank(b.index.as_deref()))
            .then(
                a.index
                    .as_deref()
                    .unwrap_or("~")
                    .cmp(b.index.as_deref().unwrap_or("~")),
            )
            .then(key(b).total_cmp(&key(a)))
    });
    if use_for == "parking" {
        items.sort_by(|a, b| key(b).total_cmp(&key(a)));
    }
    let items: Vec<&Fund> = items
        .into_iter()
        .take(q.limit.unwrap_or(200).min(2000))
        .collect();
    let note = match use_for {
        "parking" => {
            "For money needed within days or weeks: they hold overnight loans or short debt, so the value barely moves. Liquid funds charge a tiny exit load (up to 0.007%) if sold within 7 days; overnight funds charge none."
        }
        "index" => {
            "For 3+ years: funds following the same index hold the same shares, so the gap in what they returned is mostly their costs and tracking. Within each index, the top one kept the most."
        }
        _ => {
            "Most active funds trail their index after costs: about three in four Indian large-cap funds did over 10 years (SPIVA India, S&P Dow Jones Indices, 2025). No method here picks the ones that won't."
        }
    };
    Json(
        serde_json::json!({ "as_of": f.as_of, "use": use_for, "note": note, "n": f.items.iter().filter(|x| x.use_for == use_for).count(), "items": items, "source": "AMFI (portal.amfiindia.com)" }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn funds_are_sorted_into_their_use_and_index() {
        assert_eq!(
            use_for("Debt Scheme - Overnight Fund", "Axis Overnight Fund").0,
            "parking"
        );
        assert_eq!(
            use_for("Debt Scheme - Liquid Fund", "HDFC Liquid Fund").0,
            "parking"
        );
        let (u, i) = use_for(
            "Other Scheme - Index Funds",
            "UTI Nifty Next 50 Index Fund - Direct Growth",
        );
        assert_eq!((u.as_str(), i.as_deref()), ("index", Some("Nifty Next 50")));
        assert_eq!(
            use_for("Other Scheme - Index Funds", "UTI Nifty 50 Index Fund")
                .1
                .as_deref(),
            Some("Nifty 50")
        );
        assert_eq!(
            use_for("Other Scheme - Index Funds", "Motilal Nifty 500 Index Fund")
                .1
                .as_deref(),
            Some("Nifty 500")
        );
        assert_eq!(
            use_for("Equity Scheme - Large Cap Fund", "Some Bluechip Fund").0,
            "active"
        );
        assert_eq!(
            use_for(
                "Other Scheme - Index Funds",
                "Kotak NIFTY 100 Low Volatility 30 Index Fund"
            )
            .1
            .as_deref(),
            Some("Nifty 100 Low Volatility 30")
        );
        assert_eq!(
            use_for(
                "Other Scheme - Index Funds",
                "ABSL Nifty 50 Equal Weight Index Fund"
            )
            .1
            .as_deref(),
            Some("Nifty 50 Equal Weight")
        );
        assert!(index_rank(Some("Nifty 50")) < index_rank(Some("Gold")));
    }
}
