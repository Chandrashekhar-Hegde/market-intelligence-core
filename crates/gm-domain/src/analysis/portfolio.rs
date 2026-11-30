//! Risk of a portfolio you paste in (symbol and how much of each): nothing is stored.
//!
//! - **Weights:** by value today.
//! - **History:** on the days every holding traded, the portfolio's daily return is
//!   `Σ wᵢ·(e^{rᵢ} − 1)` with today's weights held constant (rebalanced daily, the usual
//!   simplification; stated).
//! - **Risk:** VaR/ES (historical and Student t) and the worst fall come from `risk::measure`,
//!   the same code as for one instrument.
//! - **Who carries the risk:** each holding's share of the portfolio's volatility is its Euler
//!   contribution (Tasche 1999), `RCᵢ = wᵢ·(Σw)ᵢ / σₚ`, on the Ledoit–Wolf shrunk covariance.
//!   The shares sum to 100%. A holding can carry more risk than its weight (it swings more,
//!   or moves with the rest) or less.
//! - **One factor:** the share of the holdings' joint movement explained by their first
//!   principal component (correlation matrix): how much of the portfolio is one bet.
use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use super::{
    multi::{corr_matrix, ledoit_wolf, pca},
    numeric, risk,
};

/// Trading days in a year, for annualising (as everywhere in the domain).
const PERIODS_PER_YEAR: f64 = 252.0;
/// Most holdings analysed at once (as Compare and Your mix).
pub const MAX_HOLDINGS: usize = 10;
/// Fewest shared trading days for a portfolio's risk (about three months).
pub const MIN_COMMON_DAYS: usize = 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Contribution {
    pub symbol: String,
    pub value: f64,
    pub weight: f64,
    /// Share of the portfolio's volatility this holding carries (all shares sum to 1).
    pub risk_share: f64,
    /// Its own yearly volatility.
    pub vol_annual: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PortfolioRisk {
    pub value: f64,
    pub n_common_days: usize,
    pub first_date: NaiveDate,
    pub last_date: NaiveDate,
    /// Yearly volatility from the shrunk covariance, √(w'Σw).
    pub vol_annual: f64,
    /// The same from the portfolio's own daily history.
    pub vol_annual_history: f64,
    pub risk: risk::Risk,
    pub contributions: Vec<Contribution>,
    /// Share of joint movement in the first principal component (None for one holding).
    pub first_factor_share: Option<f64>,
    pub covariance_shrinkage: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortfolioError {
    Count(usize),
    NoValue(String),
    TooFewCommonDays(usize),
}

impl std::fmt::Display for PortfolioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Count(n) => write!(f, "paste 1 to {MAX_HOLDINGS} holdings ({n} given)"),
            Self::NoValue(s) => write!(f, "{s}: no value (quantity × price must be above 0)"),
            Self::TooFewCommonDays(n) => write!(
                f,
                "the holdings share only {n} trading days; at least {MIN_COMMON_DAYS} are needed"
            ),
        }
    }
}

/// `holdings`: (symbol, value today) in one currency. `series`: each holding's daily closes,
/// in the same order.
pub fn analyze(
    holdings: &[(String, f64)],
    series: &[Vec<(NaiveDate, f64)>],
) -> Result<PortfolioRisk, PortfolioError> {
    let k = holdings.len();
    if !(1..=MAX_HOLDINGS).contains(&k) || series.len() != k {
        return Err(PortfolioError::Count(k));
    }
    if let Some((s, _)) = holdings.iter().find(|(_, v)| !(v.is_finite() && *v > 0.0)) {
        return Err(PortfolioError::NoValue(s.clone()));
    }
    let maps: Vec<BTreeMap<NaiveDate, f64>> = series
        .iter()
        .map(|p| {
            p.iter()
                .copied()
                .filter(|(_, v)| v.is_finite() && *v > 0.0)
                .collect()
        })
        .collect();
    let common: Vec<NaiveDate> = maps[0]
        .keys()
        .copied()
        .filter(|d| maps.iter().all(|m| m.contains_key(d)))
        .collect();
    if common.len() < MIN_COMMON_DAYS + 1 {
        return Err(PortfolioError::TooFewCommonDays(common.len()));
    }
    let returns: Vec<Vec<f64>> = maps
        .iter()
        .map(|m| {
            common
                .windows(2)
                .map(|w| (m[&w[1]] / m[&w[0]]).ln())
                .collect()
        })
        .collect();
    let total: f64 = holdings.iter().map(|(_, v)| v).sum();
    let w: Vec<f64> = holdings.iter().map(|(_, v)| v / total).collect();
    let n = common.len() - 1;
    let port_log: Vec<f64> = (0..n)
        .map(|t| (1.0 + (0..k).map(|i| w[i] * returns[i][t].exp_m1()).sum::<f64>()).ln())
        .collect();
    // The portfolio as an index from 100, for the worst fall.
    let mut level = 100.0;
    let mut index = vec![(common[0], level)];
    for (d, r) in common[1..].iter().zip(&port_log) {
        level *= r.exp();
        index.push((*d, level));
    }
    let measured = risk::measure(&port_log, &index, None, PERIODS_PER_YEAR);
    let (cov, shrinkage) = ledoit_wolf(&returns);
    let sw: Vec<f64> = (0..k)
        .map(|i| (0..k).map(|j| cov[i][j] * w[j]).sum())
        .collect();
    let var_p: f64 = (0..k).map(|i| w[i] * sw[i]).sum();
    let sigma = var_p.sqrt();
    let contributions = holdings
        .iter()
        .enumerate()
        .map(|(i, (symbol, value))| Contribution {
            symbol: symbol.clone(),
            value: *value,
            weight: w[i],
            risk_share: w[i] * sw[i] / var_p,
            vol_annual: (cov[i][i] * PERIODS_PER_YEAR).sqrt(),
        })
        .collect();
    // The same PCA as Compare: of the sample correlation of daily returns.
    let first_factor_share = (k >= 2).then(|| {
        pca(&corr_matrix(&returns))
            .explained
            .first()
            .copied()
            .unwrap_or(0.0)
    });
    Ok(PortfolioRisk {
        value: total,
        n_common_days: common.len(),
        first_date: common[0],
        last_date: *common.last().expect("non-empty"),
        vol_annual: sigma * PERIODS_PER_YEAR.sqrt(),
        vol_annual_history: numeric::variance(&port_log).sqrt() * PERIODS_PER_YEAR.sqrt(),
        risk: measured,
        contributions,
        first_factor_share,
        covariance_shrinkage: shrinkage,
    })
}
