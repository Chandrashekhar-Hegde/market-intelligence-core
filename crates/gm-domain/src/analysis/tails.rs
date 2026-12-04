//! Fat tails (0.19, #264): how wild the extremes are.
//!
//! - **Power-law tail** (Clauset, Shalizi & Newman 2009): above a threshold x_min, the chance of a
//!   loss bigger than x falls like x^(−ζ); ζ ≈ 3 for shares (the "inverse cubic law", Gopikrishnan
//!   et al. 1998). Maximum likelihood for the exponent, and x_min where the fitted tail is closest
//!   to the data (Kolmogorov-Smirnov), as the `powerlaw` package does.
//! - **Extreme value theory** (Pickands-Balkema-de Haan): losses beyond a high threshold follow a
//!   generalised Pareto distribution. Fitted by maximum likelihood, it gives the 1-in-100 and
//!   1-in-1,000-day losses (McNeil & Frey 2000).
//! - **Backtest:** the 99% loss limit from the last `WINDOW` days, from EVT and from replaying the
//!   past, against the next day, on every day; Kupiec and Christoffersen as the other limits.
use serde::{Deserialize, Serialize};

use super::{
    numeric::nelder_mead,
    validation::{VarBacktest, var_backtest},
};

/// The threshold above which losses are treated as extreme: the worst 5% of days (McNeil & Frey
/// 2000 use about the worst 10% of a 1,000-day window; 5% of 2,500 days keeps 125 points).
pub const THRESHOLD_Q: f64 = 0.95;
/// Days behind each walk-forward loss limit: two years, as the validation's warm-up.
pub const WINDOW: usize = 500;
/// The EVT fit is renewed every this many days in the backtest (about a month).
pub const REFIT: usize = 21;
/// The fewest points above x_min a power-law fit may rest on (Clauset et al. warn that fewer
/// than about 50 give unreliable exponents).
pub const MIN_TAIL: usize = 50;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PowerLaw {
    /// Density exponent α: p(x) ∝ x^(−α).
    pub alpha: f64,
    /// Tail exponent ζ = α − 1: P(loss > x) ∝ x^(−ζ). About 3 for shares.
    pub zeta: f64,
    pub xmin: f64,
    pub n_tail: usize,
    /// Kolmogorov-Smirnov distance between the fitted and the data's tail.
    pub ks: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gpd {
    /// Shape: above 0 is a fat (power-law) tail with ζ = 1/ξ.
    pub xi: f64,
    pub beta: f64,
    pub threshold: f64,
    pub n_excess: usize,
    pub n: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tails {
    pub power_law: Option<PowerLaw>,
    pub gpd: Option<Gpd>,
    /// Daily loss (log return, positive) exceeded 1 day in 100 and 1 day in 1,000.
    pub var_99: Option<f64>,
    pub var_999: Option<f64>,
    /// Average loss on the days beyond `var_99`.
    pub es_99: Option<f64>,
    /// Walk-forward 99% limits: EVT and replaying the past.
    pub backtest_evt: Option<VarBacktest>,
    pub backtest_hist: Option<VarBacktest>,
}

pub fn tails(returns: &[f64]) -> Tails {
    let losses: Vec<f64> = returns.iter().filter(|r| **r < 0.0).map(|r| -r).collect();
    let gpd = fit_gpd(returns);
    let (evt, hist) = backtest(returns).unzip();
    Tails {
        power_law: power_law(&losses),
        var_99: gpd.as_ref().map(|g| evt_var(g, 0.99)),
        var_999: gpd.as_ref().map(|g| evt_var(g, 0.999)),
        es_99: gpd.as_ref().and_then(|g| evt_es(g, 0.99)),
        gpd,
        backtest_evt: evt,
        backtest_hist: hist,
    }
}

/// Continuous power law above x_min, x_min chosen to minimise the KS distance over the data's
/// own values (all but the largest), the exponent by maximum likelihood:
/// α = 1 + n / Σ ln(x / x_min).
pub fn power_law(data: &[f64]) -> Option<PowerLaw> {
    let mut x: Vec<f64> = data.iter().copied().filter(|v| *v > 0.0).collect();
    x.sort_by(f64::total_cmp);
    let mut candidates = x.clone();
    candidates.dedup();
    candidates.pop();
    let mut best: Option<PowerLaw> = None;
    for &xmin in &candidates {
        if x.len() - x.partition_point(|v| *v < xmin) < MIN_TAIL {
            break;
        }
        if let Some(f) = fit_at(&x, xmin)
            && best.as_ref().is_none_or(|b| f.ks < b.ks)
        {
            best = Some(f);
        }
    }
    best
}

/// The power law above a given x_min (`x` sorted): α = 1 + n / Σ ln(x / x_min), and the KS
/// distance between the empirical CDF i/n and the fitted 1 − (x/x_min)^(1−α). As the `powerlaw`
/// package with that x_min.
pub fn fit_at(x: &[f64], xmin: f64) -> Option<PowerLaw> {
    let tail = &x[x.partition_point(|v| *v < xmin)..];
    let n = tail.len();
    let s: f64 = tail.iter().map(|v| (v / xmin).ln()).sum();
    if n == 0 || s <= 0.0 {
        return None;
    }
    let alpha = 1.0 + n as f64 / s;
    let ks = tail
        .iter()
        .enumerate()
        .map(|(i, v)| (i as f64 / n as f64 - (1.0 - (v / xmin).powf(1.0 - alpha))).abs())
        .fold(0.0, f64::max);
    Some(PowerLaw {
        alpha,
        zeta: alpha - 1.0,
        xmin,
        n_tail: n,
        ks,
    })
}

/// Generalised Pareto on the losses beyond the `THRESHOLD_Q` quantile of losses (returns
/// negated), by maximum likelihood: n ln β + (1 + 1/ξ) Σ ln(1 + ξ y/β).
pub fn fit_gpd(returns: &[f64]) -> Option<Gpd> {
    let mut losses: Vec<f64> = returns.iter().map(|r| -r).collect();
    losses.sort_by(f64::total_cmp);
    let n = losses.len();
    let threshold = losses[((THRESHOLD_Q * (n - 1) as f64).round() as usize).min(n - 1)];
    let y: Vec<f64> = losses
        .iter()
        .filter(|l| **l > threshold)
        .map(|l| l - threshold)
        .collect();
    if y.len() < 20 {
        return None;
    }
    let nll = |p: &[f64]| {
        let (xi, beta) = (p[0], p[1].exp());
        let mut s = y.len() as f64 * beta.ln();
        for v in &y {
            let z = 1.0 + xi * v / beta;
            if z <= 0.0 {
                return f64::INFINITY;
            }
            s += if xi.abs() < 1e-9 {
                v / beta
            } else {
                (1.0 + 1.0 / xi) * z.ln()
            };
        }
        s
    };
    let mean = y.iter().sum::<f64>() / y.len() as f64;
    let (p, _, _) = nelder_mead(nll, &[0.1, mean.ln()], 0.1, 1e-12, 5_000);
    Some(Gpd {
        xi: p[0],
        beta: p[1].exp(),
        threshold,
        n_excess: y.len(),
        n,
    })
}

/// The daily loss exceeded with probability 1 − p (McNeil & Frey 2000):
/// u + β/ξ · ((n/N_u · (1 − p))^(−ξ) − 1).
pub fn evt_var(g: &Gpd, p: f64) -> f64 {
    let ratio = g.n as f64 / g.n_excess as f64 * (1.0 - p);
    if g.xi.abs() < 1e-9 {
        g.threshold - g.beta * ratio.ln()
    } else {
        g.threshold + g.beta / g.xi * (ratio.powf(-g.xi) - 1.0)
    }
}

/// Average loss beyond the p limit: (VaR + β − ξ u) / (1 − ξ). None when ξ ≥ 1 (no mean).
pub fn evt_es(g: &Gpd, p: f64) -> Option<f64> {
    (g.xi < 1.0).then(|| (evt_var(g, p) + g.beta - g.xi * g.threshold) / (1.0 - g.xi))
}

/// Walk-forward 99% loss limits on every day with `WINDOW` days behind it: EVT (refitted every
/// `REFIT` days) and the window's own 99th percentile loss. None under two years of tests.
pub fn backtest(returns: &[f64]) -> Option<(VarBacktest, VarBacktest)> {
    if returns.len() < WINDOW + 250 {
        return None;
    }
    let mut evt_hits = Vec::new();
    let mut hist_hits = Vec::new();
    let mut limit = f64::NAN;
    for t in WINDOW..returns.len() {
        let w = &returns[t - WINDOW..t];
        if (t - WINDOW).is_multiple_of(REFIT) {
            limit = fit_gpd(w).map_or(f64::NAN, |g| evt_var(&g, 0.99));
        }
        let mut l: Vec<f64> = w.iter().map(|r| -r).collect();
        l.sort_by(f64::total_cmp);
        let hist = l[((0.99 * (WINDOW - 1) as f64).round() as usize).min(WINDOW - 1)];
        let loss = -returns[t];
        if limit.is_finite() {
            evt_hits.push(loss > limit);
        }
        hist_hits.push(loss > hist);
    }
    Some((
        var_backtest(0.99, &evt_hits),
        var_backtest(0.99, &hist_hits),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand_chacha::ChaCha8Rng;
    use rand_distr::{Distribution, StandardNormal, StudentT};

    #[test]
    fn a_pure_power_law_gives_back_its_exponent() {
        // P(X > x) = x^(−3) above 1: x = U^(−1/3).
        let mut rng = ChaCha8Rng::seed_from_u64(1);
        let x: Vec<f64> = (0..5_000)
            .map(|_| {
                let u: f64 = rand_distr::StandardUniform.sample(&mut rng);
                (1.0 - u).powf(-1.0 / 3.0)
            })
            .collect();
        let p = power_law(&x).unwrap();
        assert!((p.zeta - 3.0).abs() < 0.25, "{p:?}");
    }

    #[test]
    fn a_gpd_sample_gives_back_its_shape_and_scale() {
        // 95% of losses uniform below 1, the worst 5% = 1 + GPD(ξ = 0.25, β = 0.5) by inverse
        // transform: the 95% threshold sits at 1, so the excesses are the GPD sample.
        let mut rng = ChaCha8Rng::seed_from_u64(2);
        let (xi, beta) = (0.25, 0.5);
        let mut r: Vec<f64> = (0..19_000)
            .map(|_| -Distribution::<f64>::sample(&rand_distr::StandardUniform, &mut rng))
            .collect();
        for _ in 0..1_000 {
            let u: f64 = rand_distr::StandardUniform.sample(&mut rng);
            r.push(-(1.0 + beta / xi * ((1.0 - u).powf(-xi) - 1.0)));
        }
        let g = fit_gpd(&r).unwrap();
        assert!(
            (g.xi - xi).abs() < 0.08 && (g.beta / beta - 1.0).abs() < 0.12,
            "{g:?}"
        );
    }

    #[test]
    fn fat_tailed_days_need_evt_and_its_limit_holds() {
        // Student-t(3) days: the replayed 99th percentile from 500 days is noisy, EVT holds.
        let mut rng = ChaCha8Rng::seed_from_u64(3);
        let t = StudentT::new(3.0).unwrap();
        let r: Vec<f64> = (0..3_000).map(|_| 0.01 * t.sample(&mut rng)).collect();
        let (evt, _) = backtest(&r).unwrap();
        assert!(evt.pass, "{evt:?}");
        let tl = tails(&r);
        assert!(tl.var_999.unwrap() > tl.var_99.unwrap() && tl.es_99.unwrap() > tl.var_99.unwrap());
        // t(3): tail exponent near 3.
        let z = tl.power_law.unwrap().zeta;
        assert!((2.0..4.5).contains(&z), "{z}");
    }

    #[test]
    fn bell_curve_days_have_thin_tails() {
        let mut rng = ChaCha8Rng::seed_from_u64(4);
        let r: Vec<f64> = (0..5_000)
            .map(|_| 0.01 * Distribution::<f64>::sample(&StandardNormal, &mut rng))
            .collect::<Vec<f64>>();
        assert!(
            fit_gpd(&r).unwrap().xi < 0.1,
            "a bell curve's tail is not a power law"
        );
    }
}
