//! Mutual funds from AMFI: direct-growth schemes with their 1-month, 3-month and 1-year returns.
//! Since 0.39 only the planner reads them, for its cash choice (the typical overnight fund),
//! until the trade planner replaces Plan; Explore's fund lists and `/api/v1/funds` are gone.

use std::time::Duration;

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
