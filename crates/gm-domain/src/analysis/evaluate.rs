//! The evaluation kit (0.38, #380): the tests a rule must pass before it can drive a call, in one
//! place, so every study judges the same way. docs/FORMULAS.md chapter 6 derives each.
//!
//! - **The bar rises with every idea tried:** Bonferroni and Holm over the tries ledger
//!   (`docs/tries.json`), so the 699th idea needs a bigger t than the first.
//! - **Clustered t** (Petersen 2009): trades on the same day are not independent; the standard
//!   error sums residuals within each day first.
//! - **Segments:** an edge must hold in most periods, not one lucky stretch.
//! - **Combinatorially purged cross-validation** (López de Prado 2018, ch. 12): every way of
//!   choosing test groups, with a gap either side so no training day overlaps a test day's
//!   outcome.
//! - **The probability of backtest overfitting** (Bailey, Borwein, López de Prado & Zhu 2017):
//!   how often the variant that looked best in one half is below the middle in the other.
//! - **Placebo:** the same number of random entries; how often luck does as well.
//! - **Capacity:** the most money a day before the square-root impact eats half the edge.
//!
//! The deflated Sharpe is `setup::deflated_sharpe`.
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, Uniform};
use statrs::distribution::{ContinuousCDF, Normal};

use super::{impact::IMPACT_Y, numeric};

/// The false-finding rate the bar allows across every try: 5%, the convention.
pub const FAMILY_ALPHA: f64 = 0.05;

/// The two-sided |t| a result needs when `tries` ideas have been tried (Bonferroni):
/// Φ⁻¹(1 − α / (2·tries)).
pub fn bonferroni_t(tries: usize) -> f64 {
    let z = Normal::new(0.0, 1.0).expect("standard normal");
    z.inverse_cdf(1.0 - FAMILY_ALPHA / (2.0 * tries.max(1) as f64))
}

/// Holm's step-down (Holm 1979): which of these p-values are findings at family rate `alpha`.
/// Sorted ascending, the k-th smallest (from 0) passes while p ≤ α / (m − k); the first failure
/// stops it. Never rejects less than Bonferroni.
pub fn holm(p: &[f64], alpha: f64) -> Vec<bool> {
    let m = p.len();
    let mut order: Vec<usize> = (0..m).collect();
    order.sort_by(|&a, &b| p[a].total_cmp(&p[b]));
    let mut pass = vec![false; m];
    for (k, &i) in order.iter().enumerate() {
        if p[i] > alpha / (m - k) as f64 {
            break;
        }
        pass[i] = true;
    }
    pass
}

/// The t of a mean with standard errors clustered by `cluster` (one key per value, e.g. the
/// day): var = G/(G−1) · Σ_g (Σ_{i∈g} (x_i − x̄))² / N², as statsmodels' OLS on a constant with
/// `cov_type="cluster"` gives it. None with fewer than two clusters.
pub fn clustered_t(x: &[f64], cluster: &[i64]) -> Option<f64> {
    if x.len() != cluster.len() || x.is_empty() {
        return None;
    }
    let mean = numeric::mean(x);
    let mut sums: std::collections::BTreeMap<i64, f64> = std::collections::BTreeMap::new();
    for (v, c) in x.iter().zip(cluster) {
        *sums.entry(*c).or_default() += v - mean;
    }
    let g = sums.len() as f64;
    if g < 2.0 {
        return None;
    }
    let n = x.len() as f64;
    let var = g / (g - 1.0) * sums.values().map(|s| s * s).sum::<f64>() / (n * n);
    (var > 0.0).then(|| mean / var.sqrt())
}

/// The mean of each of `k` equal consecutive segments (the last takes any remainder), and how
/// many were positive.
pub fn segments(x: &[f64], k: usize) -> (Vec<f64>, usize) {
    let size = x.len() / k.max(1);
    if size == 0 {
        return (Vec::new(), 0);
    }
    let means: Vec<f64> = (0..k)
        .map(|i| {
            let end = if i + 1 == k { x.len() } else { (i + 1) * size };
            numeric::mean(&x[i * size..end])
        })
        .collect();
    let positive = means.iter().filter(|m| **m > 0.0).count();
    (means, positive)
}

/// Every split of `n` ordered observations into `groups` consecutive groups with `test` of them
/// held out: (train, test) indices. Training observations within `gap` of a test group, on
/// either side, are dropped (purge before, embargo after).
pub fn cpcv(n: usize, groups: usize, test: usize, gap: usize) -> Vec<(Vec<usize>, Vec<usize>)> {
    let bounds: Vec<(usize, usize)> = (0..groups)
        .map(|g| (g * n / groups, (g + 1) * n / groups))
        .collect();
    combinations(groups, test)
        .into_iter()
        .map(|held| {
            let test_idx: Vec<usize> = held
                .iter()
                .flat_map(|&g| bounds[g].0..bounds[g].1)
                .collect();
            let train_idx: Vec<usize> = (0..n)
                .filter(|&i| {
                    held.iter().all(|&g| {
                        let (a, b) = bounds[g];
                        i + gap < a || i >= b + gap
                    })
                })
                .collect();
            (train_idx, test_idx)
        })
        .collect()
}

/// Every k-subset of 0..n, in lexicographic order.
fn combinations(n: usize, k: usize) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    let mut c: Vec<usize> = (0..k).collect();
    if k > n {
        return out;
    }
    loop {
        out.push(c.clone());
        let Some(i) = (0..k).rev().find(|&i| c[i] != i + n - k) else {
            return out;
        };
        c[i] += 1;
        for j in i + 1..k {
            c[j] = c[j - 1] + 1;
        }
    }
}

/// Sharpe ratio of the rows `rows` of column `col` (mean over sample standard deviation).
fn sharpe(perf: &[Vec<f64>], rows: &[usize], col: usize) -> f64 {
    let x: Vec<f64> = rows.iter().map(|&r| perf[r][col]).collect();
    let sd = numeric::variance(&x).sqrt();
    if sd > 0.0 {
        numeric::mean(&x) / sd
    } else {
        0.0
    }
}

/// The probability of backtest overfitting by combinatorially symmetric cross-validation
/// (Bailey et al. 2017). `perf[t][v]` is variant v's result in period t. The periods are cut into
/// `s` (even) consecutive groups; for every choice of half of them, the variant with the best
/// Sharpe ratio in that half is ranked in the other half, ω = rank / (N + 1), λ = ln(ω/(1−ω)).
/// PBO is the share of λ ≤ 0: how often the in-sample winner is at or below the middle out of
/// sample. Near 0.5 for luck; near 0 for a real, stable edge.
pub fn pbo(perf: &[Vec<f64>], s: usize) -> Option<f64> {
    let (t, n) = (perf.len(), perf.first()?.len());
    if s < 2 || s % 2 == 1 || t < s || n < 2 {
        return None;
    }
    let groups: Vec<Vec<usize>> = (0..s)
        .map(|g| (g * t / s..(g + 1) * t / s).collect())
        .collect();
    let combos = combinations(s, s / 2);
    let mut overfit = 0;
    for c in &combos {
        let train: Vec<usize> = c.iter().flat_map(|&g| groups[g].clone()).collect();
        let test: Vec<usize> = (0..s)
            .filter(|g| !c.contains(g))
            .flat_map(|g| groups[g].clone())
            .collect();
        let is: Vec<f64> = (0..n).map(|v| sharpe(perf, &train, v)).collect();
        let best = (0..n).max_by(|&a, &b| is[a].total_cmp(&is[b]).then(b.cmp(&a)))?;
        let oos: Vec<f64> = (0..n).map(|v| sharpe(perf, &test, v)).collect();
        let rank = 1 + oos.iter().filter(|x| **x < oos[best]).count();
        let w = rank as f64 / (n as f64 + 1.0);
        if (w / (1.0 - w)).ln() <= 0.0 {
            overfit += 1;
        }
    }
    Some(overfit as f64 / combos.len() as f64)
}

/// The placebo p-value: the share of `draws` sets of `n` random entries from `pool` (every entry
/// the rule could have taken, at random) whose mean is at least `observed`, as (1 + hits) /
/// (1 + draws). Seeded, so the same seed gives the same p.
pub fn placebo_p(observed: f64, pool: &[f64], n: usize, draws: usize, seed: u64) -> Option<f64> {
    if pool.is_empty() || n == 0 {
        return None;
    }
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    let pick = Uniform::new(0, pool.len()).ok()?;
    let hits = (0..draws)
        .filter(|_| (0..n).map(|_| pool[pick.sample(&mut rng)]).sum::<f64>() / n as f64 >= observed)
        .count();
    Some((1 + hits) as f64 / (1 + draws) as f64)
}

/// The most money a day a rule can trade before the square-root impact Y·σ·√(Q/V) costs half its
/// edge (`edge` and `sigma_daily` as shares): Q = V · (edge / (2·Y·σ))².
pub fn capacity(edge: f64, sigma_daily: f64, daily_value: f64) -> Option<f64> {
    (edge > 0.0 && sigma_daily > 0.0 && daily_value > 0.0)
        .then(|| daily_value * (edge / (2.0 * IMPACT_Y * sigma_daily)).powi(2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand_distr::StandardNormal;

    /// One try needs |t| ≥ 1.96; the ledger's 698 need about 3.97: the bar rises with tries.
    #[test]
    fn the_bar_rises_with_every_try() {
        assert!((bonferroni_t(1) - numeric::Z_975).abs() < 1e-9);
        assert!(
            (bonferroni_t(698) - 3.97).abs() < 0.01,
            "{}",
            bonferroni_t(698)
        );
        assert!(bonferroni_t(10) < bonferroni_t(100));
    }

    /// Holm (1979)'s step-down: rejects in order and stops at the first failure; never fewer than
    /// Bonferroni.
    #[test]
    fn holm_steps_down_and_stops() {
        let p = [0.01, 0.04, 0.03, 0.005];
        // Sorted 0.005 ≤ .05/4, 0.01 ≤ .05/3, 0.03 > .05/2: stops; 0.04 not reached.
        assert_eq!(holm(&p, 0.05), vec![true, false, false, true]);
        let bonf: Vec<bool> = p.iter().map(|x| *x <= 0.05 / 4.0).collect();
        assert!(holm(&p, 0.05).iter().zip(&bonf).all(|(h, b)| *h || !*b));
    }

    /// Clustering by day shrinks the t when trades on a day move together, and leaves it about
    /// the same when they don't.
    #[test]
    fn clustered_t_is_smaller_when_a_day_moves_together() {
        let mut rng = ChaCha8Rng::seed_from_u64(1);
        let (mut x, mut ind, mut day) = (Vec::new(), Vec::new(), Vec::new());
        for d in 0..200 {
            let shock: f64 = StandardNormal.sample(&mut rng);
            for _ in 0..10 {
                let e: f64 = StandardNormal.sample(&mut rng);
                x.push(0.05 + shock + 0.3 * e);
                ind.push(0.05 + e);
                day.push(d);
            }
        }
        let naive = numeric::t_stat(&x);
        let clustered = clustered_t(&x, &day).unwrap();
        assert!(clustered < naive / 2.0, "{clustered} vs {naive}");
        let (n2, c2) = (numeric::t_stat(&ind), clustered_t(&ind, &day).unwrap());
        assert!((c2 / n2 - 1.0).abs() < 0.3, "{c2} vs {n2}");
    }

    #[test]
    fn segments_count_the_positive_periods() {
        let x = [1.0, 1.0, -1.0, -3.0, 2.0, 2.0, 2.0];
        let (means, pos) = segments(&x, 3);
        assert_eq!(means, vec![1.0, -2.0, 2.0]);
        assert_eq!(pos, 2);
    }

    /// C(6, 2) = 15 splits; no training index within the gap of a test group; together they
    /// cover every index.
    #[test]
    fn cpcv_purges_both_sides_of_each_test_group() {
        let splits = cpcv(60, 6, 2, 3);
        assert_eq!(splits.len(), 15);
        for (train, test) in &splits {
            for &i in train {
                assert!(
                    test.iter().all(|&j| i.abs_diff(j) > 3),
                    "{i} too near the test"
                );
            }
            assert_eq!(test.len(), 20);
        }
    }

    /// Pure luck gives a PBO near one half; one variant with a real edge among noise gives
    /// near 0.
    #[test]
    fn pbo_is_one_half_for_luck_and_low_for_a_real_edge() {
        let mut rng = ChaCha8Rng::seed_from_u64(2);
        let noise: Vec<Vec<f64>> = (0..400)
            .map(|_| (0..30).map(|_| StandardNormal.sample(&mut rng)).collect())
            .collect();
        let luck = pbo(&noise, 10).unwrap();
        assert!((luck - 0.5).abs() < 0.2, "{luck}");
        let mut edge = noise.clone();
        for row in &mut edge {
            row[7] += 0.5;
        }
        let real = pbo(&edge, 10).unwrap();
        assert!(real < 0.05, "{real}");
    }

    /// A mean far above the pool's is rarely matched by luck; the pool's own mean often is; the
    /// same seed gives the same p.
    #[test]
    fn placebo_separates_an_edge_from_luck() {
        let pool: Vec<f64> = (0..1000).map(|i| (i % 7) as f64 - 3.0).collect();
        let p_edge = placebo_p(1.0, &pool, 100, 999, 3).unwrap();
        let p_luck = placebo_p(0.0, &pool, 100, 999, 3).unwrap();
        assert!(p_edge < 0.01 && p_luck > 0.3, "{p_edge} {p_luck}");
        assert_eq!(p_luck, placebo_p(0.0, &pool, 100, 999, 3).unwrap());
    }

    /// At capacity the impact is half the edge.
    #[test]
    fn capacity_is_where_impact_eats_half_the_edge() {
        let (edge, sigma, v) = (0.004, 0.02, 5e8);
        let q = capacity(edge, sigma, v).unwrap();
        let cost = super::super::impact::impact(q, v, sigma).unwrap();
        assert!((cost - edge / 2.0).abs() < 1e-12, "{cost}");
    }
}
