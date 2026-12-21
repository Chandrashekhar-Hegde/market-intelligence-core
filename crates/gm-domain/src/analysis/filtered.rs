//! Does a fan built for today's volatility hold its range better than replaying the past as it
//! was? Walk-forward, on dates the fits never saw.
//!
//! At separate windows of each period from `WARMUP` on, two 90% ranges are compared:
//! - **past stretches:** the 5th–95th percentile of every earlier window of that length;
//! - **filtered historical simulation** (Barone-Adesi et al. 1999 [R17]): GARCH(1,1)-t refitted
//!   once a year on data before the date. Its standardised days `z = ε/σ` are replayed in runs
//!   and scaled by the volatility the path reaches, starting from that date's, so a stormy date
//!   gets a wide range and a calm one a narrow range.
//!
//! The filtered range is used for the chart at a period only where it held closer to 90% and
//! wasn't too narrow (one-sided binomial, the same test as the "maths real" check).
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, StandardUniform};
use serde::{Deserialize, Serialize};

use super::{
    montecarlo::{optimal_block_length, standardised},
    validation::{CHANCE_HORIZONS, WARMUP},
    volatility::{Garch, fit_garch},
};

/// Simulated futures per date in the test (each 5%/95% quantile is then good to about ±1
/// percentile; the test counts hundreds of dates, so this is not the binding error).
const PATHS: usize = 400;
/// GARCH is refitted this often in the walk-forward (about a year).
const REFIT_EVERY: usize = 250;
/// z of a range that held too rarely: one-sided 1%, the one constant in `plain` (0.37, #375).
use super::plain::TOO_NARROW_Z;
/// Fixed seed: the test is the same every time it runs on the same data.
const SEED: u64 = 0x5EED_F175;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilteredCheck {
    pub horizon_days: usize,
    /// Separate dates scored.
    pub n: usize,
    /// Share of dates whose outcome fell inside each 90% range (the aim is 0.90).
    pub held_filtered: f64,
    pub held_past: f64,
    /// Whether the chart uses the filtered fan at this period.
    pub better: bool,
}

fn z_of(held: f64, n: usize) -> f64 {
    (held - 0.9) / (0.9 * 0.1 / n.max(1) as f64).sqrt()
}

/// Whether the filtered range should lead: closer to 90%, and not too narrow unless plain replay
/// is too narrow as well (GOLDBEES, 1 week, 30 Nov 2026: 85.8% against 81.7%, both short).
pub fn prefer_filtered(filtered: f64, past: f64, n: usize) -> bool {
    (filtered - 0.9).abs() < (past - 0.9).abs()
        && (z_of(filtered, n) > -TOO_NARROW_Z || z_of(past, n) <= -TOO_NARROW_Z)
}

/// The 5th and 95th percentile of an `h`-day log return from filtered replay.
fn filtered_range(
    z: &[f64],
    mean: f64,
    g: &Garch,
    var0: f64,
    h: usize,
    rng: &mut ChaCha8Rng,
) -> (f64, f64) {
    let squared: Vec<f64> = z.iter().map(|x| x * x).collect();
    let restart = 1.0 / optimal_block_length(&squared).max(1.0);
    let mut sums: Vec<f64> = (0..PATHS)
        .map(|_| {
            let (mut pos, mut var, mut sum) = (usize::MAX, var0, 0.0);
            for _ in 0..h {
                let u: f64 = StandardUniform.sample(rng);
                pos = if pos == usize::MAX || u < restart {
                    let v: f64 = StandardUniform.sample(rng);
                    ((v * z.len() as f64) as usize).min(z.len() - 1)
                } else {
                    (pos + 1) % z.len()
                };
                let e = var.sqrt() * z[pos];
                var = g.omega + g.alpha * e * e + g.beta * var;
                sum += mean + e;
            }
            sum
        })
        .collect();
    sums.sort_by(f64::total_cmp);
    let q = |p: f64| sums[((p * PATHS as f64) as usize).min(PATHS - 1)];
    (q(0.05), q(0.95))
}

/// One check per period in `CHANCE_HORIZONS`; empty for a history too short to fit GARCH.
pub fn check(returns: &[f64], periods_per_year: f64) -> Vec<FilteredCheck> {
    if returns.len() < WARMUP + 100 {
        return Vec::new();
    }
    // GARCH refitted once a year, each on data before its date; and, for each date, the
    // conditional variance for the next day given the fit and the data up to that date.
    let mut fits: Vec<(usize, Garch, f64, Vec<f64>)> = Vec::new();
    let mut t = WARMUP;
    while t < returns.len() {
        if let Some(g) = fit_garch(&returns[..t], periods_per_year) {
            let (mean, z) = standardised(&returns[..t], &g);
            fits.push((t, g, mean, z));
        }
        t += REFIT_EVERY;
    }
    if fits.is_empty() {
        return Vec::new();
    }
    let mut cum = vec![0.0];
    for r in returns {
        cum.push(cum[cum.len() - 1] + r);
    }
    CHANCE_HORIZONS
        .iter()
        .filter_map(|&h| {
            let mut rng = ChaCha8Rng::seed_from_u64(SEED ^ h as u64);
            let (mut n, mut held_f, mut held_p) = (0usize, 0usize, 0usize);
            let mut earlier: Vec<f64> = Vec::new();
            let mut next_window = 0usize;
            let mut t = WARMUP;
            while t + h <= returns.len() {
                // The latest fit made on data before t, and its variance carried up to t.
                let Some((at, g, mean, z)) = fits.iter().rev().find(|f| f.0 <= t) else {
                    t += h;
                    continue;
                };
                let mut var = g.next_variance;
                for x in &returns[*at..t] {
                    let e = x - mean;
                    var = g.omega + g.alpha * e * e + g.beta * var;
                }
                // `next_variance` is for the day after the fit's data; the loop above moves it
                // to the day after t. (At t == at it is already that.)
                let (lo, hi) = filtered_range(z, *mean, g, var, h, &mut rng);
                while next_window + h <= t {
                    earlier.push(cum[next_window + h] - cum[next_window]);
                    next_window += 1;
                }
                let mut sorted = earlier.clone();
                sorted.sort_by(f64::total_cmp);
                let q = |p: f64| sorted[((p * sorted.len() as f64) as usize).min(sorted.len() - 1)];
                let y = cum[t + h] - cum[t];
                held_f += usize::from(lo <= y && y <= hi);
                held_p += usize::from(q(0.05) <= y && y <= q(0.95));
                n += 1;
                t += h;
            }
            if n < 10 {
                return None;
            }
            let (f, p) = (held_f as f64 / n as f64, held_p as f64 / n as f64);
            Some(FilteredCheck {
                horizon_days: h,
                n,
                held_filtered: f,
                held_past: p,
                better: prefer_filtered(f, p, n),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand_distr::Normal;

    /// Returns with volatility clusters: GARCH(1,1) with known parameters.
    fn clustered(n: usize, seed: u64) -> Vec<f64> {
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        let z = Normal::new(0.0, 1.0).unwrap();
        let (omega, alpha, beta): (f64, f64, f64) = (2e-6, 0.10, 0.88);
        let mut var: f64 = omega / (1.0 - alpha - beta);
        (0..n)
            .map(|_| {
                let e = var.sqrt() * z.sample(&mut rng);
                var = omega + alpha * e * e + beta * var;
                e
            })
            .collect()
    }

    #[test]
    fn on_clustered_volatility_the_filtered_range_holds_closer_to_ninety() {
        let r = clustered(3000, 5);
        let checks = check(&r, 252.0);
        let day = checks.iter().find(|c| c.horizon_days == 1).unwrap();
        // Past stretches mix calm and stormy days, so their 90% range misses in storms; the
        // filtered range follows today's volatility.
        assert!(
            (day.held_filtered - 0.9).abs() < (day.held_past - 0.9).abs(),
            "{day:?}"
        );
        assert!((day.held_filtered - 0.9).abs() < 0.03, "{day:?}");
        assert!(day.better);
    }

    #[test]
    fn when_both_ranges_are_too_narrow_the_closer_one_is_used() {
        let pick = prefer_filtered;
        assert!(pick(0.858, 0.817, 393), "both short of 90%: the closer one");
        assert!(!pick(0.85, 0.90, 393), "plain replay holds: keep it");
        assert!(pick(0.89, 0.86, 93));
    }

    #[test]
    fn a_stormy_day_gets_a_wider_range_than_a_calm_one() {
        let r = clustered(1500, 9);
        let g = fit_garch(&r, 252.0).unwrap();
        let (mean, z) = standardised(&r, &g);
        let mut rng = ChaCha8Rng::seed_from_u64(1);
        let long_run = g.omega / (1.0 - g.alpha - g.beta);
        let (lo_c, hi_c) = filtered_range(&z, mean, &g, long_run * 0.25, 5, &mut rng);
        let (lo_s, hi_s) = filtered_range(&z, mean, &g, long_run * 4.0, 5, &mut rng);
        assert!(
            hi_s - lo_s > 2.0 * (hi_c - lo_c),
            "calm {lo_c:.4}..{hi_c:.4} stormy {lo_s:.4}..{hi_s:.4}"
        );
    }
}
