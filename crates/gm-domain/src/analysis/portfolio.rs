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
    /// Sample correlation of the holdings' daily returns, in holding order (0.23: the heatmap).
    #[serde(default)]
    pub correlation: Vec<Vec<f64>>,
    /// The portfolio as an index from 100 on its first shared day (0.23: its own line, and its
    /// beta to the market).
    #[serde(default)]
    pub index: Vec<(NaiveDate, f64)>,
}

/// How to cancel the market part of a holding (0.23, #251). Selling index futures worth
/// `notional` = β × value is the minimum-variance hedge: the hedge ratio that leaves the least
/// swing is the slope of the holding's returns on the index's, and the share of the swing it
/// removes is that regression's R² (Ederington 1979, "The Hedging Performance of the New Futures
/// Markets", J. Finance 34(1), doi:10.1111/j.1540-6261.1979.tb02077.x). What is left is the
/// holdings' own risk, `own_vol_annual`. Futures track the index closely but not exactly (basis),
/// and lots are fixed sizes, so a real hedge is the nearest whole number of lots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hedge {
    pub benchmark: String,
    pub beta: f64,
    pub r_squared: f64,
    pub notional: f64,
    pub own_vol_annual: f64,
}

pub fn hedge(value: f64, exposure: &risk::BenchmarkExposure) -> Hedge {
    Hedge {
        benchmark: exposure.symbol.clone(),
        beta: exposure.beta,
        r_squared: exposure.r_squared,
        notional: exposure.beta * value,
        own_vol_annual: exposure.idiosyncratic_vol_annual,
    }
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
    let correlation = corr_matrix(&returns);
    let first_factor_share =
        (k >= 2).then(|| pca(&correlation).explained.first().copied().unwrap_or(0.0));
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
        correlation,
        index,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng as _;
    use rand_chacha::ChaCha8Rng;
    use rand_distr::{Distribution, Normal};

    /// A holding built as 1.3 × the market plus its own noise: the hedge recovers β ≈ 1.3, sells
    /// futures worth 1.3 × its value, and says how much of the swing that removes.
    #[test]
    fn the_hedge_recovers_a_known_beta() {
        let mut rng = ChaCha8Rng::seed_from_u64(7);
        let (zm, ze) = (
            Normal::new(0.0, 0.01).unwrap(),
            Normal::new(0.0, 0.006).unwrap(),
        );
        let d0 = NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
        let (mut m, mut h) = (100.0f64, 100.0f64);
        let (mut market, mut holding) = (Vec::new(), Vec::new());
        for t in 0..1000 {
            let d = d0 + chrono::Days::new(t);
            let rm: f64 = zm.sample(&mut rng);
            m *= rm.exp();
            h *= (1.3 * rm + ze.sample(&mut rng)).exp();
            market.push((d, m));
            holding.push((d, h));
        }
        let x = risk::exposure("^NSEI", &holding, &market, 252.0).unwrap();
        let hd = hedge(1e6, &x);
        assert!((hd.beta - 1.3).abs() < 0.05, "{hd:?}");
        assert!((hd.notional - 1.3e6).abs() < 0.05e6, "{hd:?}");
        // R² = 1.3²·0.01² / (1.3²·0.01² + 0.006²) ≈ 0.82.
        assert!((0.78..0.86).contains(&hd.r_squared), "{hd:?}");
    }
}
