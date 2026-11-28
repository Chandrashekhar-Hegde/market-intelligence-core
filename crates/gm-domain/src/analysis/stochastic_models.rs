//! Stochastic calculus that earned its place (Phase 0.12 research, scripts/research/
//! stochastic_check.py). On 10 years of the NIFTY 50, no stochastic model beat the past-stretches
//! range from 1 day to 1 month, but Merton's (1976) jump-diffusion
//!     dS/S = μ dt + σ dW + (J − 1) dN,   N ~ Poisson(λ), ln J ~ N(μ_J, σ_J²)
//! held its 3-month 9-in-10 range 89 times in 100 against 85 for past stretches, with the same
//! pinball loss. So it gives the 3-month range. Also here: Itô's volatility drag.

use serde::{Deserialize, Serialize};
use statrs::distribution::{ContinuousCDF, Normal};

use super::numeric;

/// Daily parameters of the jump-diffusion's log return.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Merton {
    pub mu: f64,
    pub sigma: f64,
    /// Jumps a day (λ), and the mean and spread of a jump's log size.
    pub lambda: f64,
    pub mu_j: f64,
    pub sigma_j: f64,
}

/// Jump counts summed in a day's likelihood (P(more than 5 jumps in a day) is negligible).
const DAILY_JUMPS: usize = 5;
/// Fitted on at most this many recent days (about 3 years), as in the research.
pub const FIT_DAYS: usize = 750;

fn npdf(x: f64, m: f64, s: f64) -> f64 {
    let z = (x - m) / s;
    (-0.5 * z * z).exp() / (s * (2.0 * std::f64::consts::PI).sqrt())
}

fn poisson(k: usize, lam: f64) -> f64 {
    let mut p = (-lam).exp();
    for i in 1..=k {
        p *= lam / i as f64;
    }
    p
}

/// Maximum likelihood on daily log returns (the last `FIT_DAYS`), by Nelder–Mead on
/// (μ, ln σ, ln λ, μ_J, ln σ_J). None if the optimiser fails.
pub fn fit(returns: &[f64]) -> Option<Merton> {
    let r = &returns[returns.len().saturating_sub(FIT_DAYS)..];
    if r.len() < 250 {
        return None;
    }
    let sd = numeric::variance(r).sqrt();
    let nll = |p: &[f64]| {
        let (mu, s, lam, mj, sj) = (p[0], p[1].exp(), p[2].exp(), p[3], p[4].exp());
        if !(1e-6..10.0).contains(&lam) {
            return 1e12;
        }
        let w: Vec<f64> = (0..=DAILY_JUMPS).map(|k| poisson(k, lam)).collect();
        -r.iter()
            .map(|x| {
                let d: f64 = (0..=DAILY_JUMPS)
                    .map(|k| {
                        w[k] * npdf(*x, mu + k as f64 * mj, (s * s + k as f64 * sj * sj).sqrt())
                    })
                    .sum();
                (d + 1e-300).ln()
            })
            .sum::<f64>()
    };
    let start = [
        numeric::mean(r),
        (sd * 0.8).ln(),
        0.05f64.ln(),
        0.0,
        (sd * 3.0).ln(),
    ];
    let (p, _, _) = numeric::nelder_mead(nll, &start, 0.3, 1e-9, 1500);
    let m = Merton {
        mu: p[0],
        sigma: p[1].exp(),
        lambda: p[2].exp(),
        mu_j: p[3],
        sigma_j: p[4].exp(),
    };
    (m.sigma.is_finite() && m.sigma > 0.0 && m.lambda.is_finite()).then_some(m)
}

impl Merton {
    /// P(log return over `h` days ≤ x): a Poisson mixture of normals.
    pub fn cdf(&self, h: usize, x: f64) -> f64 {
        let h = h as f64;
        let lam = self.lambda * h;
        let n = Normal::new(0.0, 1.0).expect("standard normal");
        let mut total = 0.0;
        let mut weight_left = 1.0;
        let mut k = 0usize;
        while weight_left > 1e-10 && k < 400 {
            let w = poisson(k, lam);
            let m = self.mu * h + k as f64 * self.mu_j;
            let s = (self.sigma * self.sigma * h + k as f64 * self.sigma_j * self.sigma_j).sqrt();
            total += w * n.cdf((x - m) / s);
            weight_left -= w;
            k += 1;
        }
        total
    }

    /// The `p` quantile of the `h`-day log return (bisection).
    pub fn quantile(&self, h: usize, p: f64) -> f64 {
        let (mut lo, mut hi) = (-5.0, 5.0);
        for _ in 0..80 {
            let mid = 0.5 * (lo + hi);
            if self.cdf(h, mid) < p {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    }

    /// Every percentile (0..=100) of the `h`-day simple return; the ends at 0.1% and 99.9%.
    pub fn percentiles(&self, h: usize) -> Vec<f64> {
        (0..=100)
            .map(|i| {
                self.quantile(h, (i as f64 / 100.0).clamp(0.001, 0.999))
                    .exp_m1()
            })
            .collect()
    }

    /// Variance of the daily log return, diffusion plus jumps.
    pub fn daily_variance(&self) -> f64 {
        self.sigma * self.sigma
            + self.lambda * (self.mu_j * self.mu_j + self.sigma_j * self.sigma_j)
    }
}

/// Itô's volatility drag: the typical (median) path grows slower than the average by half the
/// variance, a year: g = μ − σ²/2. Returns σ²/2 for a yearly volatility.
pub fn volatility_drag(vol_annual: f64) -> f64 {
    vol_annual * vol_annual / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand_distr::{Distribution, Poisson, StandardNormal};

    fn simulate(m: &Merton, n: usize, seed: u64) -> Vec<f64> {
        let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(seed);
        let pois = Poisson::new(m.lambda).unwrap();
        (0..n)
            .map(|_| {
                let z: f64 = StandardNormal.sample(&mut rng);
                let k: f64 = pois.sample(&mut rng);
                let zj: f64 = StandardNormal.sample(&mut rng);
                m.mu + m.sigma * z + k * m.mu_j + (k.sqrt()) * m.sigma_j * zj
            })
            .collect()
    }

    #[test]
    fn fit_recovers_simulated_jumps() {
        let truth = Merton {
            mu: 0.0004,
            sigma: 0.01,
            lambda: 0.04,
            mu_j: -0.03,
            sigma_j: 0.04,
        };
        let r = simulate(&truth, 3000, 7);
        let m = fit(&r[r.len() - FIT_DAYS..]).unwrap();
        // 750 days hold about 30 jumps: the diffusion is pinned down, the jumps roughly.
        assert!((m.sigma - truth.sigma).abs() < 0.0015, "{m:?}");
        assert!(
            (m.daily_variance() / truth.daily_variance() - 1.0).abs() < 0.25,
            "{m:?}"
        );
    }

    #[test]
    fn without_jumps_it_is_the_lognormal() {
        let m = Merton {
            mu: 0.0003,
            sigma: 0.012,
            lambda: 1e-9,
            mu_j: 0.0,
            sigma_j: 0.01,
        };
        // 63 days: log return ~ N(63μ, 63σ²); its 5% quantile is 63μ − 1.645·√63·σ.
        let want = 63.0 * 0.0003 - 1.644_853_6 * (63f64).sqrt() * 0.012;
        assert!((m.quantile(63, 0.05) - want).abs() < 1e-6);
        let p = m.percentiles(63);
        assert_eq!(p.len(), 101);
        assert!(p.windows(2).all(|w| w[0] <= w[1]));
        assert!((volatility_drag(0.4) - 0.08).abs() < 1e-12);
    }
}
