//! Aftershocks (0.19, #268): how a market calms down after a crash.
//!
//! After an earthquake, aftershocks die away as a power of time, n(t) ∝ t^(−p) (Omori 1894).
//! After a market crash, excess volatility does the same (Lillo & Mantegna 2003; Petersen, Wang,
//! Havlin & Stanley 2010), which models whose memory fades exponentially (GARCH) can't produce.
//! Here: the average excess size of moves t days after each big fall, and which law describes
//! its decay better on falls the fit hasn't seen.
use serde::{Deserialize, Serialize};

/// A big fall: a day among the worst 1% of days.
pub const SHOCK_Q: f64 = 0.01;
/// Days followed after each fall (about three months).
pub const HORIZON: usize = 60;
/// Falls closer together than this are one episode: only the first counts.
pub const GAP: usize = 63;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decay {
    /// Omori exponent p in excess ∝ t^(−p).
    pub p: f64,
    /// Exponential rate λ in excess ∝ e^(−λt) (GARCH-like fading).
    pub lambda: f64,
    /// Squared error of each law's fit (log excess), on the profile it is judged on.
    pub sse_power: f64,
    pub sse_exp: f64,
    /// The same in plain excess, over every judged day (negative ones too): the log scale
    /// stresses the faint tail, this one the first weeks.
    pub sse_power_lin: f64,
    pub sse_exp_lin: f64,
}

impl Decay {
    /// Power law over exponential only when both scales agree.
    pub fn power_wins(&self) -> bool {
        self.sse_power < self.sse_exp && self.sse_power_lin < self.sse_exp_lin
    }
    /// Exponential over power law only when both scales agree.
    pub fn exp_wins(&self) -> bool {
        self.sse_exp < self.sse_power && self.sse_exp_lin < self.sse_power_lin
    }
}

/// Indices of big falls: returns at or below the `SHOCK_Q` quantile, at least `GAP` days after
/// the previous one, with `HORIZON` days after them.
pub fn shocks(returns: &[f64]) -> Vec<usize> {
    let mut s = returns.to_vec();
    s.sort_by(f64::total_cmp);
    if s.is_empty() {
        return Vec::new();
    }
    let cut = s[((SHOCK_Q * (s.len() - 1) as f64).round() as usize).min(s.len() - 1)];
    let mut out: Vec<usize> = Vec::new();
    for (i, r) in returns.iter().enumerate() {
        if *r <= cut
            && i + HORIZON < returns.len()
            && out.last().is_none_or(|&last| i >= last + GAP)
        {
            out.push(i);
        }
    }
    out
}

/// The average |r| on day t = 1..HORIZON after each fall, less the series' average |r|.
pub fn excess_profile(returns: &[f64], shocks: &[usize]) -> Vec<f64> {
    let base = returns.iter().map(|r| r.abs()).sum::<f64>() / returns.len().max(1) as f64;
    (1..=HORIZON)
        .map(|t| {
            shocks.iter().map(|&s| returns[s + t].abs()).sum::<f64>() / shocks.len().max(1) as f64
                - base
        })
        .collect()
}

/// Fits both laws on `fit` (log excess against log t, and against t, on days with excess > 0),
/// and scores each on `judge`.
pub fn decay(fit: &[f64], judge: &[f64]) -> Option<Decay> {
    let pts = |e: &[f64]| -> Vec<(f64, f64)> {
        e.iter()
            .enumerate()
            .filter(|(_, v)| **v > 0.0)
            .map(|(i, v)| ((i + 1) as f64, v.ln()))
            .collect()
    };
    let line = |xy: &[(f64, f64)]| -> Option<(f64, f64)> {
        let n = xy.len() as f64;
        if n < 5.0 {
            return None;
        }
        let mx = xy.iter().map(|p| p.0).sum::<f64>() / n;
        let my = xy.iter().map(|p| p.1).sum::<f64>() / n;
        let sxx: f64 = xy.iter().map(|p| (p.0 - mx).powi(2)).sum();
        let b = xy.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f64>() / sxx;
        Some((my - b * mx, b))
    };
    let f = pts(fit);
    let power: Vec<(f64, f64)> = f.iter().map(|(t, y)| (t.ln(), *y)).collect();
    let (a_pow, b_pow) = line(&power)?;
    let (a_exp, b_exp) = line(&f)?;
    let j = pts(judge);
    let sse =
        |pred: &dyn Fn(f64) -> f64| j.iter().map(|(t, y)| (y - pred(*t)).powi(2)).sum::<f64>();
    let lin = |pred: &dyn Fn(f64) -> f64| {
        judge
            .iter()
            .enumerate()
            .map(|(i, y)| (y - pred((i + 1) as f64).exp()).powi(2))
            .sum::<f64>()
    };
    Some(Decay {
        p: -b_pow,
        lambda: -b_exp,
        sse_power: sse(&|t| a_pow + b_pow * t.ln()),
        sse_exp: sse(&|t| a_exp + b_exp * t),
        sse_power_lin: lin(&|t| a_pow + b_pow * t.ln()),
        sse_exp_lin: lin(&|t| a_exp + b_exp * t),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand_chacha::ChaCha8Rng;
    use rand_distr::{Distribution, StandardNormal};

    /// Calm days with a crash every 200 days, after which volatility relaxes as `relax(t)`.
    fn series(relax: impl Fn(f64) -> f64, seed: u64) -> Vec<f64> {
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        (0..40_000)
            .map(|i| {
                let t = i % 200;
                let z: f64 = StandardNormal.sample(&mut rng);
                if t == 0 {
                    -0.15
                } else {
                    0.01 * z * (1.0 + relax(t as f64))
                }
            })
            .collect()
    }

    #[test]
    fn omori_aftershocks_fit_a_power_law_better_than_exponential_fading() {
        let r = series(|t| 3.0 * t.powf(-0.8), 1);
        let s = shocks(&r);
        assert!(s.len() > 150, "{}", s.len());
        let (a, b) = s.split_at(s.len() / 2);
        let d = decay(&excess_profile(&r, a), &excess_profile(&r, b)).unwrap();
        assert!(d.power_wins(), "{d:?}");
        assert!(d.p > 0.4 && d.p < 1.2, "{d:?}");
    }

    #[test]
    fn garch_like_fading_fits_an_exponential_better() {
        let r = series(|t| 3.0 * (-0.08 * t).exp(), 2);
        let s = shocks(&r);
        let (a, b) = s.split_at(s.len() / 2);
        let d = decay(&excess_profile(&r, a), &excess_profile(&r, b)).unwrap();
        assert!(d.exp_wins(), "{d:?}");
    }
}
