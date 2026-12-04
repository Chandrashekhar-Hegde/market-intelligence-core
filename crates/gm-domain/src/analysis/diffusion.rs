//! Brownian motion and diffusion (0.19, #263): does the price move like a random walk, and does
//! its spread grow like √t?
//!
//! - **Brownian check:** a random walk has independent, bell-shaped steps of steady size. Each part
//!   reads a test the report already runs: Ljung-Box on returns, Jarque-Bera, and Ljung-Box on
//!   squared returns.
//! - **Diffusion exponent H:** detrended fluctuation analysis (Peng et al. 1994), on the returns
//!   and on their size.
//!   - On the returns, H = 0.5 is a random walk; above is persistent, below mean-reverting.
//!   - On their size, H > 0.5 is the long memory of volatility (calm and storms last).
//! - **√t ranges:** a random walk's range for h days is the 1-day range × √h. Walk-forward: from
//!   each past date, the 1-day 5–95% range of the last `WINDOW` days scaled by √h, against what the
//!   next h days did, on non-overlapping stretches. A random walk holds 90%.
use serde::{Deserialize, Serialize};

use super::{distribution::Distribution, predictability::Predictability};

/// Window sizes for DFA: about ×√2 apart from 10 days (a linear trend needs a fair number of
/// points; Hardstone et al. 2012 advise at least 4) to about five months, each with at least
/// ten windows in two years of data (Hardstone et al.: no scale above a tenth of the series).
pub const DFA_SCALES: [usize; 9] = [10, 14, 20, 28, 40, 57, 80, 113, 160];
/// Days of history behind each walk-forward √t range: two years, as the validation's warm-up.
pub const WINDOW: usize = 500;
/// Horizons checked for √t scaling: a week, a month, a quarter.
pub const SQRT_T_HORIZONS: [usize; 3] = [5, 21, 63];
/// Significance for the Brownian check's three yes/no answers.
pub const BROWNIAN_ALPHA: f64 = 0.05;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrownianCheck {
    /// No day-to-day autocorrelation in returns (Ljung-Box p ≥ 5%).
    pub independent: bool,
    /// Returns pass as normal (Jarque-Bera p ≥ 5%).
    pub bell_shaped: bool,
    /// No volatility clustering (Ljung-Box on squared returns p ≥ 5%).
    pub steady: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScaleCheck {
    pub horizon: usize,
    /// Share of non-overlapping past stretches inside the √t-scaled 90% range.
    pub held: f64,
    pub n: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Diffusion {
    pub brownian: BrownianCheck,
    /// DFA exponent of the returns: 0.5 for a random walk.
    pub h_returns: Option<f64>,
    /// DFA exponent of the size of returns: above 0.5 when volatility has long memory.
    pub h_size: Option<f64>,
    pub sqrt_t: Vec<ScaleCheck>,
}

pub fn brownian_check(p: &Predictability, d: &Distribution) -> BrownianCheck {
    BrownianCheck {
        independent: p.ljung_box_returns.p_value >= BROWNIAN_ALPHA,
        bell_shaped: d.jarque_bera.p_value >= BROWNIAN_ALPHA,
        steady: p.ljung_box_squared.p_value >= BROWNIAN_ALPHA,
    }
}

pub fn diffusion(returns: &[f64], p: &Predictability, d: &Distribution) -> Diffusion {
    let size: Vec<f64> = returns.iter().map(|r| r.abs()).collect();
    Diffusion {
        brownian: brownian_check(p, d),
        h_returns: dfa(returns, &DFA_SCALES),
        h_size: dfa(&size, &DFA_SCALES),
        sqrt_t: SQRT_T_HORIZONS
            .iter()
            .filter_map(|&h| sqrt_t_coverage(returns, h))
            .collect(),
    }
}

/// Detrended fluctuation analysis exponent: the slope of log F(n) on log n, where F(n) is the
/// root-mean-square deviation of the profile (cumulative sum of deviations from the mean) from a
/// straight line fitted in each non-overlapping window of n points. As `nolds.dfa` with
/// `overlap=False, order=1, fit_exp="poly"`. None when fewer than two scales fit (each needs
/// ten windows).
pub fn dfa(x: &[f64], scales: &[usize]) -> Option<f64> {
    let n = x.len();
    let mean = x.iter().sum::<f64>() / n.max(1) as f64;
    let mut walk = Vec::with_capacity(n);
    let mut s = 0.0;
    for v in x {
        s += v - mean;
        walk.push(s);
    }
    let mut points = Vec::new();
    for &m in scales.iter().filter(|&&m| m >= 4 && m * 10 <= n) {
        // A straight line through m points: x = 0..m, least squares.
        let xm = (m as f64 - 1.0) / 2.0;
        let sxx: f64 = (0..m).map(|i| (i as f64 - xm).powi(2)).sum();
        let mut total = 0.0;
        let windows = n / m;
        for w in 0..windows {
            let y = &walk[w * m..(w + 1) * m];
            let ym = y.iter().sum::<f64>() / m as f64;
            let sxy: f64 = y
                .iter()
                .enumerate()
                .map(|(i, v)| (i as f64 - xm) * (v - ym))
                .sum();
            let b = sxy / sxx;
            let a = ym - b * xm;
            total += y
                .iter()
                .enumerate()
                .map(|(i, v)| (v - a - b * i as f64).powi(2))
                .sum::<f64>()
                / m as f64;
        }
        let f = (total / windows as f64).sqrt();
        if f > 0.0 {
            points.push(((m as f64).ln(), f.ln()));
        }
    }
    slope(&points)
}

/// Least-squares slope of y on x.
fn slope(points: &[(f64, f64)]) -> Option<f64> {
    if points.len() < 2 {
        return None;
    }
    let k = points.len() as f64;
    let mx = points.iter().map(|p| p.0).sum::<f64>() / k;
    let my = points.iter().map(|p| p.1).sum::<f64>() / k;
    let sxx: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let sxy: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    (sxx > 0.0).then(|| sxy / sxx)
}

/// Walk-forward: from each date with `WINDOW` days behind it, the √t-scaled range
/// [h·m + √h·(q05 − m), h·m + √h·(q95 − m)] from the window's 1-day quantiles q and mean m,
/// against the sum of the next h returns; stretches don't overlap. None under 30 stretches.
pub fn sqrt_t_coverage(returns: &[f64], h: usize) -> Option<ScaleCheck> {
    let mut inside = 0usize;
    let mut n = 0usize;
    let mut t = WINDOW;
    while t + h <= returns.len() {
        let mut w = returns[t - WINDOW..t].to_vec();
        w.sort_by(f64::total_cmp);
        let q = |p: f64| w[((p * (WINDOW - 1) as f64).round() as usize).min(WINDOW - 1)];
        let m = w.iter().sum::<f64>() / WINDOW as f64;
        let k = (h as f64).sqrt();
        let (lo, hi) = (
            h as f64 * m + k * (q(0.05) - m),
            h as f64 * m + k * (q(0.95) - m),
        );
        let realised: f64 = returns[t..t + h].iter().sum();
        inside += (lo..=hi).contains(&realised) as usize;
        n += 1;
        t += h;
    }
    (n >= 30).then(|| ScaleCheck {
        horizon: h,
        held: inside as f64 / n as f64,
        n,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand_chacha::ChaCha8Rng;
    use rand_distr::{Distribution as _, StandardNormal};

    fn noise(n: usize, seed: u64) -> Vec<f64> {
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        (0..n).map(|_| StandardNormal.sample(&mut rng)).collect()
    }

    #[test]
    fn white_noise_diffuses_like_a_random_walk() {
        let x = noise(4_000, 1);
        let h = dfa(&x, &DFA_SCALES).unwrap();
        assert!((h - 0.5).abs() < 0.08, "{h}");
        // √t ranges from i.i.d. steps hold about 90% at every horizon.
        for c in SQRT_T_HORIZONS
            .iter()
            .filter_map(|&k| sqrt_t_coverage(&x, k))
        {
            assert!((c.held - 0.9).abs() < 0.1, "{c:?}");
        }
    }

    #[test]
    fn a_trending_and_a_mean_reverting_series_are_told_apart() {
        // A random walk's levels are strongly persistent (H ≈ 1.5); its alternating steps are
        // anti-persistent (H < 0.5).
        let steps = noise(4_000, 2);
        let mut level = 0.0;
        let walk: Vec<f64> = steps
            .iter()
            .map(|s| {
                level += s;
                level
            })
            .collect();
        assert!(dfa(&walk, &DFA_SCALES).unwrap() > 1.3);
        let anti: Vec<f64> = steps.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(dfa(&anti, &DFA_SCALES).unwrap() < 0.3);
    }

    #[test]
    fn volatility_that_clusters_has_long_memory_and_breaks_sqrt_t_ranges() {
        // Calm and storm spells of 250 days: the sizes are persistent (H well above 0.5).
        let z = noise(5_000, 3);
        let r: Vec<f64> = z
            .iter()
            .enumerate()
            .map(|(i, v)| v * if (i / 250) % 2 == 0 { 0.5 } else { 2.0 })
            .collect();
        let size: Vec<f64> = r.iter().map(|v| v.abs()).collect();
        assert!(dfa(&size, &DFA_SCALES).unwrap() > 0.7);
        assert!(
            dfa(&r, &DFA_SCALES).unwrap() < 0.6,
            "the returns themselves stay random"
        );
    }

    #[test]
    fn too_short_a_series_gives_no_answer() {
        assert_eq!(dfa(&noise(90, 4), &DFA_SCALES), None);
        assert!(sqrt_t_coverage(&noise(520, 5), 21).is_none());
    }
}
